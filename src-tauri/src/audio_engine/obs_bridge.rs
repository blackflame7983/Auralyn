//! #223の明示有効化専用。共有メモリの正本はdocs/protocols/OBS_PCM_V1.md。
use anyhow::{bail, ensure, Context, Result};
use std::ptr::NonNull;
use std::sync::{
    atomic::{AtomicBool, AtomicU32, Ordering::SeqCst},
    Arc,
};
use windows::{
    core::{PCWSTR, PWSTR},
    Win32::{
        Foundation::{
            CloseHandle, GetLastError, LocalFree, ERROR_ALREADY_EXISTS, HANDLE, HLOCAL,
            INVALID_HANDLE_VALUE,
        },
        Security::{
            Authorization::{
                ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
                SDDL_REVISION_1,
            },
            GetTokenInformation, TokenUser, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, TOKEN_QUERY,
            TOKEN_USER,
        },
        System::{
            Memory::{
                CreateFileMappingW, MapViewOfFile, UnmapViewOfFile, FILE_MAP_WRITE,
                MEMORY_MAPPED_VIEW_ADDRESS, PAGE_READWRITE,
            },
            Threading::{GetCurrentProcess, OpenProcessToken},
        },
    },
};

pub const MAGIC: u32 = 0x41555043;
pub const CAPACITY: usize = 16384;
pub const HEADER_WORDS: usize = 16;
pub const WORDS: usize = HEADER_WORDS + CAPACITY * 3;
pub const BYTES: usize = WORDS * 4;
const EPOCH: usize = 8;
const STATE: usize = 9;
const WRITE: usize = 10;

fn protocol_minor(rate: u32) -> Result<u32> {
    match rate {
        // 既存の送信は旧受信側へ接続できる1.0のままにする。
        44100 | 48000 | 96000 => Ok(0),
        88200 | 176400 | 192000 => Ok(1),
        _ => bail!("OBS直接送信は44.1/48/88.2/96/176.4/192kHzに対応しています"),
    }
}

pub fn mapping_name(endpoint: &str) -> Result<String> {
    ensure!(
        !endpoint.is_empty()
            && endpoint.len() <= 48
            && endpoint
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-'),
        "OBS試作endpointは1〜48文字のASCII英数字・_・-だけを指定してください"
    );
    Ok(format!("Local\\Auralyn.OBS.PoC.v1.{endpoint}"))
}

struct LocalAllocation(HLOCAL);
impl Drop for LocalAllocation {
    fn drop(&mut self) {
        // SAFETY: ConvertSid/ConvertStringSecurityDescriptorが返した所有権を一度だけ解放する。
        unsafe {
            let _ = LocalFree(Some(self.0));
        }
    }
}
struct Handle(HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: 成功したWin32 APIから取得した専有HANDLEだけを一度だけ閉じる。
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}
struct Mapping {
    pointer: NonNull<AtomicU32>,
    _handle: Handle,
}
// SAFETY: mappingのページは移動せず、全wordへのアクセスはAtomicU32だけを使う。
unsafe impl Send for Mapping {}
// SAFETY: 共有するwordは全てatomicで、参照の存続中はArcがmappingの解放を防ぐ。
unsafe impl Sync for Mapping {}
impl Mapping {
    fn word(&self, index: usize) -> &AtomicU32 {
        assert!(index < WORDS);
        // SAFETY: OSのページ境界はAtomicU32の整列を満たし、indexはBYTES内に検証済み。
        unsafe { &*self.pointer.as_ptr().add(index) }
    }
    fn create(endpoint: &str, rate: u32) -> Result<Self> {
        let minor = protocol_minor(rate)?;
        let name: Vec<u16> = mapping_name(endpoint)?
            .encode_utf16()
            .chain(Some(0))
            .collect();
        // 現在のユーザーSIDだけを明示許可。既定DACLへ依存しない。
        let mut raw_token = HANDLE::default();
        // SAFETY: 有効な現在processと書込み可能なHANDLE出力先を渡す。
        unsafe {
            OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut raw_token)?;
        }
        let token = Handle(raw_token);
        let mut length = 0;
        // SAFETY: 生存するtokenに対して、NULL bufferで必要長だけを問い合わせる。
        unsafe {
            let _ = GetTokenInformation(token.0, TokenUser, None, 0, &mut length);
        }
        ensure!(
            length > 0 && length <= 65536,
            "ユーザー情報の長さを取得できません"
        );
        let mut buffer = vec![0usize; (length as usize).div_ceil(size_of::<usize>())];
        // SAFETY: usize境界のbufferに必要長以上を確保し、成功時だけTOKEN_USERとして読む。
        unsafe {
            GetTokenInformation(
                token.0,
                TokenUser,
                Some(buffer.as_mut_ptr().cast()),
                length,
                &mut length,
            )?;
        }
        // SAFETY: 成功したTokenUser照会の構造体は必要長内にあり、bufferは参照中生存する。
        let user = unsafe { &*buffer.as_ptr().cast::<TOKEN_USER>() };
        let mut sid = PWSTR::null();
        // SAFETY: TOKEN_USER内のSIDと有効な出力先を渡し、bufferを呼出し中保持する。
        unsafe {
            ConvertSidToStringSidW(user.User.Sid, &mut sid)?;
        }
        let _sid_allocation = LocalAllocation(HLOCAL(sid.0.cast()));
        // SAFETY: 成功した変換のNUL終端文字列を、LocalFree guardが解放する前にコピーする。
        let sid = unsafe { sid.to_string()? };
        let sddl: Vec<u16> = format!("D:P(A;;GA;;;SY)(A;;GA;;;{sid})")
            .encode_utf16()
            .chain(Some(0))
            .collect();
        let mut descriptor = PSECURITY_DESCRIPTOR::default();
        // SAFETY: NUL終端SDDLと有効な出力先を渡し、生成領域は所有guardで解放する。
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                PCWSTR(sddl.as_ptr()),
                SDDL_REVISION_1,
                &mut descriptor,
                None,
            )?;
        }
        let _descriptor_allocation = LocalAllocation(HLOCAL(descriptor.0));
        let security = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor.0,
            bInheritHandle: false.into(),
        };
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(1);
        let handle = loop {
            // SAFETY: name/descriptorは呼出し中生存し、ページ領域は検証済みの固定サイズ。
            let raw = unsafe {
                CreateFileMappingW(
                    INVALID_HANDLE_VALUE,
                    Some(&security),
                    PAGE_READWRITE,
                    0,
                    BYTES as u32,
                    PCWSTR(name.as_ptr()),
                )?
            };
            // GetLastErrorは成功直後に読む。既存mappingを再初期化しない。
            // SAFETY: 現在threadのerror値を読むだけで、ポインターを参照しない。
            let existed = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
            let handle = Handle(raw);
            if !existed {
                break handle;
            }
            drop(handle);
            if std::time::Instant::now() >= deadline {
                bail!("OBS試作endpointは既に使用中です");
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        };
        // SAFETY: 新規作成した生存HANDLEを、作成時と同じサイズだけmapする。
        let view = unsafe { MapViewOfFile(handle.0, FILE_MAP_WRITE, 0, 0, BYTES) };
        let pointer =
            NonNull::new(view.Value.cast::<AtomicU32>()).context("OBS試作mappingを開けません")?;
        let mapping = Self {
            pointer,
            _handle: handle,
        };
        // OSがゼロ初期化した領域も、読取側の接続開始に備えてatomicだけで更新する。
        for i in 0..WORDS {
            mapping.word(i).store(0, SeqCst);
        }
        for n in 0..CAPACITY {
            mapping.word(HEADER_WORDS + n * 3).store(u32::MAX, SeqCst);
        }
        for (index, value) in [
            (1, 1),
            (2, minor),
            (3, BYTES as u32),
            (4, CAPACITY as u32),
            (5, 2),
            (6, rate),
            (7, std::process::id()),
            (EPOCH, 1),
        ] {
            mapping.word(index).store(value, SeqCst);
        }
        mapping.word(0).store(MAGIC, SeqCst);
        Ok(mapping)
    }
}
impl Drop for Mapping {
    fn drop(&mut self) {
        // SAFETY: MapViewOfFileが返した先頭addressを一度だけ解放し、HANDLEはまだ生存する。
        unsafe {
            let _ = UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS {
                Value: self.pointer.as_ptr().cast(),
            });
        }
    }
}

struct Shared {
    mapping: Mapping,
    enabled: AtomicBool,
    sender_taken: AtomicBool,
}
pub struct Publisher {
    shared: Arc<Shared>,
}
impl Publisher {
    pub fn create(endpoint: &str, rate: u32) -> Result<Self> {
        Ok(Self {
            shared: Arc::new(Shared {
                mapping: Mapping::create(endpoint, rate)?,
                enabled: AtomicBool::new(true),
                sender_taken: AtomicBool::new(false),
            }),
        })
    }
    pub fn sender(&self) -> Result<Sender> {
        ensure!(
            !self.shared.sender_taken.swap(true, SeqCst),
            "OBS試作の送信者は一つだけ作成できます"
        );
        Ok(Sender {
            shared: self.shared.clone(),
            cursor: 0,
            gate: None,
            failed: Vec::new(),
        })
    }
    pub(crate) fn gated_sender(
        &self,
        gate: Arc<super::mode_silence::Shared>,
        failed: Vec<Arc<AtomicBool>>,
    ) -> Result<Sender> {
        let mut sender = self.sender()?;
        sender.gate = Some(gate);
        sender.failed = failed;
        Ok(sender)
    }
    pub fn stop(&self) {
        self.shared.enabled.store(false, SeqCst);
        self.shared.mapping.word(STATE).store(2, SeqCst);
    }
    pub fn snapshot(&self) -> (u32, u32) {
        (
            self.shared.mapping.word(STATE).load(SeqCst),
            self.shared.mapping.word(WRITE).load(SeqCst),
        )
    }
}
impl Drop for Publisher {
    fn drop(&mut self) {
        self.stop();
    }
}

pub struct Sender {
    shared: Arc<Shared>,
    cursor: u32,
    gate: Option<Arc<super::mode_silence::Shared>>,
    failed: Vec<Arc<AtomicBool>>,
}
impl Sender {
    /// Blockは借用だけ。RTでArcやmappingを破棄しない。
    pub fn block(&mut self) -> Block<'_> {
        let ticket = self.gate.as_ref().map_or(0, |gate| gate.ticket());
        Block {
            sender: self,
            ticket,
            complete: false,
        }
    }
}
pub struct Block<'a> {
    sender: &'a mut Sender,
    ticket: u64,
    complete: bool,
}
impl Block<'_> {
    pub fn push(&mut self, sample: [f32; 2]) {
        let n = self.sender.cursor;
        let offset = HEADER_WORDS + (n as usize & (CAPACITY - 1)) * 3;
        let mapping = &self.sender.shared.mapping;
        mapping.word(offset).store((n << 1) | 1, SeqCst);
        for (channel, value) in sample.into_iter().enumerate() {
            mapping.word(offset + 1 + channel).store(
                if value.is_finite() {
                    value.to_bits()
                } else {
                    0
                },
                SeqCst,
            );
        }
        mapping.word(offset).store(n << 1, SeqCst);
        self.sender.cursor = n.wrapping_add(1);
    }
    pub fn complete(&mut self) {
        self.complete = true;
    }
}
impl Drop for Block<'_> {
    fn drop(&mut self) {
        let shared = &self.sender.shared;
        if !shared.enabled.load(SeqCst) {
            return;
        }
        let allowed = self.complete
            && !self.sender.failed.iter().any(|f| f.load(SeqCst))
            && self
                .sender
                .gate
                .as_ref()
                .is_none_or(|gate| !gate.active() && self.ticket == gate.ticket());
        let mapping = &shared.mapping;
        if !allowed
            && mapping
                .word(STATE)
                .compare_exchange(1, 0, SeqCst, SeqCst)
                .is_ok()
        {
            mapping.word(EPOCH).fetch_add(1, SeqCst);
        }
        mapping.word(WRITE).store(self.sender.cursor, SeqCst);
        if allowed {
            let state = mapping.word(STATE).load(SeqCst);
            // 制御側のstopと競合してもstoppedをrunningへ戻さない。
            if state != 2 {
                let _ = mapping
                    .word(STATE)
                    .compare_exchange(state, 1, SeqCst, SeqCst);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn endpoint(suffix: &str) -> String {
        format!("test-{}-{suffix}", std::process::id())
    }
    #[test]
    fn fixture_and_rt_publish_quiet_wrap_and_stop() {
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../../../docs/protocols/fixtures/obs-pcm-v1.json"
        ))
        .unwrap();
        assert_eq!(fixture["magic"], MAGIC);
        assert_eq!(fixture["mappingBytes"], BYTES);
        let publisher = Publisher::create(&endpoint("fixture"), 48000).unwrap();
        let mut sender = publisher.sender().unwrap();
        assert!(publisher.sender().is_err());
        for row in fixture["frames"].as_array().unwrap() {
            sender.cursor = row["frame"].as_u64().unwrap() as u32;
            let sample = [
                f32::from_bits(row["leftBits"].as_u64().unwrap() as u32),
                f32::from_bits(row["rightBits"].as_u64().unwrap() as u32),
            ];
            assert_eq!(
                crate::vst_host::instance::allocation_counts(|| {
                    let mut block = sender.block();
                    block.push(sample);
                    block.complete();
                }),
                (0, 0)
            );
            let offset = row["slotWord"].as_u64().unwrap() as usize;
            assert_eq!(
                publisher.shared.mapping.word(offset).load(SeqCst),
                row["tag"].as_u64().unwrap() as u32
            );
            assert_eq!(
                publisher.shared.mapping.word(offset + 1).load(SeqCst),
                sample[0].to_bits()
            );
            assert_eq!(
                publisher.shared.mapping.word(offset + 2).load(SeqCst),
                sample[1].to_bits()
            );
        }
        let epoch = publisher.shared.mapping.word(EPOCH).load(SeqCst);
        drop(sender.block());
        assert_eq!(publisher.shared.mapping.word(STATE).load(SeqCst), 0);
        assert_eq!(publisher.shared.mapping.word(EPOCH).load(SeqCst), epoch + 1);
        publisher.stop();
        {
            let mut block = sender.block();
            block.push([1.0; 2]);
            block.complete();
        }
        assert_eq!(publisher.shared.mapping.word(STATE).load(SeqCst), 2);
    }
    #[test]
    fn unsafe_names_invalid_rate_and_gated_blocks_are_rejected() {
        for name in ["", "a/b", "../a", "a\\b", "日本語"] {
            assert!(mapping_name(name).is_err());
        }
        assert!(Publisher::create(&endpoint("rate"), 123).is_err());
        for rate in [0, 22050, 384000, 768000] {
            assert!(protocol_minor(rate).is_err());
        }
        let publisher = Publisher::create(&endpoint("gate"), 44100).unwrap();
        let failed = Arc::new(AtomicBool::new(false));
        let mut controller = super::super::mode_silence::Controller::default();
        let mut sender = publisher
            .gated_sender(controller.shared.clone(), vec![failed.clone()])
            .unwrap();
        {
            let mut block = sender.block();
            block.push([f32::NAN, f32::INFINITY]);
            block.complete();
        }
        assert_eq!(publisher.shared.mapping.word(17).load(SeqCst), 0);
        failed.store(true, SeqCst);
        {
            let mut block = sender.block();
            block.push([1.0; 2]);
            block.complete();
        }
        assert_eq!(publisher.shared.mapping.word(STATE).load(SeqCst), 0);
        failed.store(false, SeqCst);
        let mut block = sender.block();
        block.push([1.0; 2]);
        controller
            .request(
                super::super::mode_silence::Request::Begin { id: "test".into() },
                1,
                true,
                false,
                false,
                false,
            )
            .unwrap();
        block.complete();
        drop(block);
        assert_eq!(publisher.shared.mapping.word(STATE).load(SeqCst), 0);
    }

    #[test]
    fn fixture_rates_select_backward_compatible_stream_minor() {
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../../../docs/protocols/fixtures/obs-pcm-v1.json"
        ))
        .unwrap();
        assert_eq!(fixture["minor"], 1);
        assert_eq!(fixture["legacyMinor"], 0);
        for row in fixture["rates"].as_array().unwrap() {
            let rate = row["rate"].as_u64().unwrap() as u32;
            let minor = row["streamMinor"].as_u64().unwrap() as u32;
            let publisher = Publisher::create(&endpoint(&format!("rate-{rate}")), rate).unwrap();
            assert_eq!(publisher.shared.mapping.word(2).load(SeqCst), minor);
            assert_eq!(publisher.shared.mapping.word(6).load(SeqCst), rate);
            let mut sender = publisher.sender().unwrap();
            assert_eq!(
                crate::vst_host::instance::allocation_counts(|| {
                    let mut block = sender.block();
                    block.push([0.25, -0.25]);
                    block.complete();
                }),
                (0, 0)
            );
            assert_eq!(publisher.shared.mapping.word(STATE).load(SeqCst), 1);
        }
    }
}
