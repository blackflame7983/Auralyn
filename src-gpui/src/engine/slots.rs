//! VST の並び：保存からの復元・子が落ちたあとの読み直し・追加・削除・入れ替え・1つずつの設定・保存・候補の検索。

use super::*;
use vst_host_lib::vst_host::is_state_not_implemented;

impl Control {
    /// 保存した並びを、同じ順・同じ ON/OFF・同じ VST の中の設定で読む。
    /// 保存が無い・読めないときも、読み終えたことを画面へ知らせる（知らせないと「読み込み中」のまま残る）。
    pub(super) fn restore_saved(&mut self) {
        self.read_saved();
        self.send_rack();
    }

    fn read_saved(&mut self) {
        let text = match std::fs::read_to_string(self.config_dir.join(RACK_FILE)) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return,
            Err(e) => {
                self.fail("read_rack", e.into());
                self.set_aside();
                return;
            }
        };
        match serde_json::from_str::<Vec<RestorePluginRequest>>(&text) {
            // 起動時と用途の切り替え後は、音声がまだ流れていないので、読み込みの遅い VST も待つ。
            Ok(requests) => requests
                .into_iter()
                .for_each(|r| self.restore_with(r, true)),
            Err(e) => {
                self.fail("read_rack", e.into());
                self.set_aside();
            }
        }
    }

    /// 読めなかった保存を `.bad` へ移す。移せなくても、この起動の間は保存せず、空で上書きしない。
    pub(super) fn set_aside(&mut self) {
        let path = self.config_dir.join(RACK_FILE);
        if let Err(e) = std::fs::rename(&path, path.with_extension("json.bad")) {
            self.fail("read_rack", e.into());
        }
        self.read_only = true;
    }

    /// 子が落ちていたら、次の子（空で始まる）に並びを、最後に保存した VST の中の設定で読み直す。
    /// 開始のあとと、VST を足す前に呼ぶ（足すと子が起き、落ちる前の並びが消えたままになる）。
    /// 復旧で選んだ `hold` の VST は読まずに並びへ残す。
    pub(super) fn recover(&mut self) {
        let current = self.current_child();
        self.recover_into(current);
    }

    /// 動いている今の子の世代。落ちていれば `None`。
    pub(super) fn current_child(&self) -> Option<u64> {
        (!self.child_gone()).then(|| self.host.engine_generation())
    }

    /// `current` は動いている今の子（`None` なら落ちていて、全部を次の子に読む）。
    pub(super) fn recover_into(&mut self, current: Option<u64>) {
        // 復旧で「再開」を選んだときは、除いた VST のほかの「読めていない」枠も読み直す。
        let retry = std::mem::take(&mut self.retry_missing)
            && self.rack.iter().any(|slot| {
                !slot.loaded
                    && !self
                        .hold
                        .as_ref()
                        .is_some_and(|h| h.holds(&slot.path, slot.class_id.as_deref()))
            });
        if !retry && !self.needs_refill() {
            // 落ちた知らせが来ないまま子が替わっていたら、音づくりだけは全部そろえる（#1106）。
            return self.refill_sound();
        }
        // もう次の子が動いていれば、その子に読んである枠はそのままにし、前の子に残した枠だけを読む（二重に読み込まない）。
        // 生きていると見た直後に届いた終了の印は、消さずに残す。
        if current.is_none() {
            self.exited.store(false, Ordering::SeqCst);
            self.refilled = self.host.engine_generation();
        }
        // 読み直した状態は、かけた構成どおりとは限らないので、次の適用で退避し直す。
        if !self.applied_part {
            self.applied_preset = None;
        }
        // 落ちる前に届いていた窓の中の設定も残し、読み直しに使う。
        self.keep_editor_states();
        let old = std::mem::take(&mut self.rack);
        self.renamed = old.iter().map(|slot| slot.id.clone()).collect();
        let hold = self.hold.take();
        // 動いている子に読み足す途中でその子が落ちたら、残りは読まずに復旧の選び方を待つ（`reload_missing` と同じ）。
        let mut cut = false;
        for slot in old {
            cut = cut || current.is_some_and(|child| self.current_child() != Some(child));
            if cut {
                self.rack.push(slot);
                continue;
            }
            // 動いている子の「読めていない」枠は、頼まれなければ読まない（落とした VST や、復旧で除いた VST かもしれない）。
            if current.is_some_and(|child| {
                if slot.loaded {
                    slot.child == child
                } else {
                    !retry
                }
            }) {
                self.rack.push(slot);
            } else if hold
                .as_ref()
                .is_some_and(|h| h.holds(&slot.path, slot.class_id.as_deref()))
            {
                // 読まずに、保存にある設定のまま「読めていない」枠として残す（保存からも消さない）。
                let id = self.placeholder();
                self.rack.push(Slot {
                    id,
                    loaded: false,
                    ..slot
                });
            } else {
                self.restore(slot.request());
            }
        }
        if current.is_some_and(|child| self.current_child() != Some(child)) {
            // 音づくりを送ると次の子を起こすので、並びだけを知らせる。
            return self.send_rack();
        }
        if current.is_some() {
            self.match_order();
        }
        // 新しい子の音づくりは既定値で始まるので、落ちる前の設定を送り直す。
        if let Some(sound) = self.sound.filter(|_| self.sound_held != sound::Held::Guess) {
            self.apply_sound(sound, None);
        } else {
            // 起動時に落ちて、まだ一度も読めていない。
            self.read_sound();
        }
        self.send_rack();
    }

    /// 復旧で選んだ VST を、読み直したあとの子から外して「読めていない」枠にする。
    /// 選ぶ前に音づくりを変える・VST を足すなどで、子が落ちる前の並びをもう読み直していたときに使う。
    pub(super) fn hold_loaded(&mut self, hold: &Hold) {
        let ids: Vec<String> = self.rack.iter().map(|slot| slot.id.clone()).collect();
        for index in 0..self.rack.len() {
            let slot = &self.rack[index];
            if !self.lives(slot) || !hold.holds(&slot.path, slot.class_id.as_deref()) {
                continue;
            }
            if let Err(e) = self.host.remove_plugin(&slot.id) {
                self.fail("remove_plugin", e);
                continue;
            }
            let id = self.placeholder();
            let slot = &mut self.rack[index];
            slot.loaded = false;
            slot.id = id;
        }
        self.renamed = ids;
        self.changed();
    }

    /// 「読めていない」枠の仮の ID。
    fn placeholder(&mut self) -> String {
        self.placeholders += 1;
        format!("missing-{}", self.placeholders)
    }

    /// 今の子が落ちている（次の命令は空の子を起こす）。前の子の遅れた知らせでは真にならない。
    pub(super) fn child_gone(&self) -> bool {
        let child = self.host.engine_generation();
        self.exited.load(Ordering::SeqCst)
            || (child > 0 && self.dead.load(Ordering::SeqCst) >= child)
    }

    /// 今の子が、並びの VST を全部は持っていない（落ちた・次の子に替わった）。
    pub(super) fn needs_refill(&self) -> bool {
        let child = self.host.engine_generation();
        self.child_gone() && (self.exited.load(Ordering::SeqCst) || self.refilled < child)
            || self
                .rack
                .iter()
                .any(|slot| slot.loaded && slot.child != child)
    }

    /// 今の子が、この枠の VST を持っている。
    fn lives(&self, slot: &Slot) -> bool {
        slot.loaded && !self.child_gone() && slot.child == self.host.engine_generation()
    }

    /// この枠を読んだ子は、もういない（落ちた知らせが来ないまま替わったときも）。
    fn buried(&self, slot: &Slot) -> bool {
        slot.child == NO_CHILD
            || (slot.child > 0
                && (slot.child != self.host.engine_generation()
                    || self.dead.load(Ordering::SeqCst) >= slot.child))
    }

    /// 世代の分からない終了（期限切れなど）は、次の子に読む前に、読んである枠を「前の子のもの」にして片づける。
    /// 印を残したまま次の子に読むと、その枠まで読み直して二重になる。
    fn settle_exit(&mut self) {
        if self.exited.swap(false, Ordering::SeqCst) {
            self.exits += 1;
            for slot in &mut self.rack {
                slot.child = NO_CHILD;
            }
        }
    }

    /// 子は読んだ VST を末尾に足すので、子の中の順を並びに合わせる。
    fn match_order(&mut self) {
        if self.needs_refill() {
            return;
        }
        let order: Vec<String> = self
            .rack
            .iter()
            .filter(|slot| slot.loaded)
            .map(|slot| slot.id.clone())
            .collect();
        if order.is_empty() {
            return;
        }
        if let Err(e) = self.host.reorder_plugins(order) {
            self.fail("reorder_plugins", e);
        }
    }

    /// 1つ読む。返すのは ID・名前・種類。音量は並びに入れるとき（`restore`）にそろえてある。
    /// `startup` は、音声の開始より前の復元（`restore_saved`）だけ真にする（遅い VST を長く待つ）。
    fn reload(
        &mut self,
        request: RestorePluginRequest,
        startup: bool,
    ) -> anyhow::Result<(String, String, Option<String>)> {
        self.settle_exit();
        let class_id = request.class_id.clone();
        let plugin = if startup {
            self.host.restore_plugin_at_startup(request)?
        } else {
            self.host.restore_plugin(request)?
        };
        Ok((plugin.id, plugin.name, plugin.class_id.or(class_id)))
    }

    /// 読めていない VST を、同じ位置のまま読み直す。読めたら子の中の順を並びに合わせる。
    pub(super) fn reload_missing(&mut self) {
        if self.needs_refill() {
            // 子が落ちていたら、読み直し（`recover`）が読めていない枠も含めて全部読むので、それで終わり。
            let all = self.child_gone();
            self.recover();
            if all || self.needs_refill() {
                return;
            }
        }
        let ids: Vec<String> = self.rack.iter().map(|slot| slot.id.clone()).collect();
        let mut reloaded = false;
        for index in 0..self.rack.len() {
            if self.rack[index].loaded {
                continue;
            }
            match self.reload(self.rack[index].request(), false) {
                Ok((id, name, class_id)) => {
                    let slot = &mut self.rack[index];
                    slot.id = id;
                    slot.name = name;
                    slot.loaded = true;
                    slot.child = self.host.engine_generation();
                    slot.class_id = class_id;
                    reloaded = true;
                }
                Err(e) => self.fail("restore_plugin", e),
            }
            // 読んだ VST で子が落ちたら、ここで止める（続けて読むと新しい子が起き、あとの読み直しと二重になる）。
            // 並びは次の操作か開始のときに `recover` が読み直す。
            if self.child_gone() || self.needs_refill() {
                break;
            }
        }
        self.renamed = ids;
        if reloaded {
            self.match_order();
        }
        self.changed();
    }

    /// 1つ読んで並びの末尾に足す。読めなければ理由を出し、同じ位置に「読めていない」枠として残す（保存から消さず、順も変えない）。
    pub(super) fn restore(&mut self, request: RestorePluginRequest) {
        self.restore_with(request, false);
    }

    fn restore_with(&mut self, mut request: RestorePluginRequest, startup: bool) {
        // 手で書き換えた保存でも、画面に出せる範囲（0〜200%）で鳴らす。
        request.gain = rack::gain_from_percent(rack::gain_percent(request.gain));
        let (id, name, loaded, class_id) = match self.reload(request.clone(), startup) {
            Ok((id, name, class_id)) => (id, name, true, class_id),
            Err(e) => {
                self.fail("restore_plugin", e);
                let name = Path::new(&request.path).file_stem().map_or_else(
                    || request.path.clone(),
                    |s| s.to_string_lossy().into_owned(),
                );
                (self.placeholder(), name, false, request.class_id)
            }
        };
        self.rack.push(Slot {
            id,
            name,
            enabled: !request.bypassed,
            muted: request.muted,
            gain: request.gain,
            loaded,
            child: self.host.engine_generation(),
            path: request.path,
            class_id,
            state: request.state,
        });
    }

    pub(super) fn add(&mut self, path: &str, class_id: Option<&str>) {
        self.recover();
        if let Some((id, name, binary, class_id)) = self.load(path, class_id) {
            self.rack.push(Slot {
                id,
                name,
                enabled: true,
                muted: false,
                gain: 1.0,
                loaded: true,
                child: self.host.engine_generation(),
                path: binary,
                class_id,
                state: None,
            });
        }
        self.changed();
    }

    /// VST の画面を開く。開けないときは、どの枠かを添えて知らせる（並びは変えない）。
    pub(super) fn open_editor(&mut self, id: &str) {
        let Some((index, id)) = self.live(id) else {
            return;
        };
        match self.host.open_editor(&id) {
            // VST の窓の中の調整は見えないので、開いたら次の適用で退避し直す。
            Ok(()) => self.applied_preset = None,
            Err(e) => {
                let _ = self.notices.send(Notice::EditorFailed {
                    name: self.rack[index].name.clone(),
                    id,
                    message: e.to_string(),
                });
            }
        }
    }

    /// 並びを保存する。`fresh` なら各 VST の中の設定も取り直す（取れなかった VST は前の設定のまま）。
    /// 読めない保存は、通常の終了でも空で上書きしない。
    pub(super) fn save(&mut self, fresh: bool) {
        if let Err(e) = self.persist(fresh, false) {
            if self.read_only {
                return;
            }
            self.fail("save_rack", e);
        }
    }

    /// 用途を切り替える前に、読めた VST の今の設定を取り、並びを保存する。
    /// 取れない・書けないときは Err。「読めていない」枠と一時除外は、保存してある設定のまま残す。
    pub(super) fn save_for_switch(&mut self) -> anyhow::Result<()> {
        self.persist(true, true)
    }

    /// `strict` なら、読めた VST の設定が1つでも取れない・保存できないときに Err。
    fn persist(&mut self, fresh: bool, strict: bool) -> anyhow::Result<()> {
        if self.read_only {
            anyhow::bail!("並びの保存を読めなかったので、上書きしません");
        }
        if fresh {
            self.capture_states(strict)?;
        }
        self.write_rack()
    }

    /// 読めた VST だけ今の設定を取る。「読めていない」枠と一時除外は元の設定を残す。
    pub(super) fn capture_states(&mut self, strict: bool) -> anyhow::Result<()> {
        self.capture_states_with(strict, AudioHost::get_plugin_state)
    }

    /// [`Self::capture_states`] の本体。試験では、子への問い合わせの代わりを `query` に渡す。
    pub(super) fn capture_states_with(
        &mut self,
        strict: bool,
        mut query: impl FnMut(&mut AudioHost, &str) -> anyhow::Result<String>,
    ) -> anyhow::Result<()> {
        // 子が落ちていたら聞かない（聞いても失敗する）。各枠は最後に保存した設定のまま残す。
        if self.child_gone() {
            return Ok(());
        }
        let mut taken = Vec::new();
        for index in 0..self.rack.len() {
            // 問い合わせは VST ごとに待つので、合間に緊急ミュートを効かせる。
            self.apply_urgent_mute();
            let slot = &self.rack[index];
            // 落ちた子に読んであった枠も、次の子は持っていないので同じ。
            if keeps_saved_state(slot.loaded) || self.buried(slot) {
                continue;
            }
            match query(&mut self.host, &slot.id) {
                Ok(state) => {
                    // 子の出力は1本の順なので、応答より前に子が送った設定は、もう届いている。古いので捨てる。
                    // このあとに届く分は新しいので残す（`KeepEditorStates` が移す）。
                    if let Ok(mut states) = self.editor_states.lock() {
                        states.remove(&slot.id);
                    }
                    taken.push((index, state));
                }
                // 設定の取得に対応しない VST は、何度聞いても取れない。保存してある設定を残し、切り替えは止めない。
                Err(e) if is_state_not_implemented(&e.to_string()) => {
                    log::warn!("{} は設定の取得に対応していません: {e}", slot.name);
                }
                Err(e) if strict => {
                    return Err(anyhow::anyhow!("{} の設定を取れません: {e}", slot.name));
                }
                Err(e) => log::warn!("{} の設定を取れません: {e}", slot.name),
            }
        }
        for (index, state) in taken {
            self.rack[index].state = Some(state);
        }
        Ok(())
    }

    /// 窓の表示中に届いた VST の設定を、並びに残して保存する。
    /// 失敗は記録だけにする（一定間隔で知らせ続けない。閉じる・止める・終了するときの保存が知らせる）。
    pub(super) fn keep_editor_states(&mut self) {
        // 構成の切り替えの途中は書かない。切り替えの終わりに、並びごと保存する。
        if !self.take_editor_states() || self.host.mode_vst_pending() {
            return;
        }
        if let Err(e) = self.persist(false, false) {
            log::warn!("VST の画面の表示中に、並びを自動保存できません: {e}");
        }
    }

    /// 届いていた設定を枠へ移す。1つでも移したら真。
    /// 読み直す前の古い ID には当てない（読み直しのあとの設定を、古い設定で上書きしないように）。
    fn take_editor_states(&mut self) -> bool {
        let states = self
            .editor_states
            .lock()
            .map(|mut states| std::mem::take(&mut *states))
            .unwrap_or_default();
        let mut moved = false;
        for (id, state) in states {
            if let Some(slot) = self.rack.iter_mut().find(|s| s.loaded && s.id == id) {
                slot.state = Some(state);
                moved = true;
            }
        }
        moved
    }

    /// 並びを書く。ファイルの内容と同じなら書かない。
    fn write_rack(&self) -> anyhow::Result<()> {
        let path = self.config_dir.join(RACK_FILE);
        if self.rack.is_empty() && rack_unreadable(&path) {
            anyhow::bail!("読めない並びを空で上書きしません");
        }
        let bytes = rack_bytes(&self.rack)?;
        if std::fs::read(&path).is_ok_and(|saved| saved == bytes) {
            return Ok(());
        }
        store::write_atomic(&path, &bytes)?;
        Ok(())
    }

    /// 並びを変えようとしたあと（成功でも失敗でも）。画面へ並び全体を送ってから保存する。
    /// 中の設定は取り直さない（変わるのは VST の窓の中だけで、窓の表示中はエンジンが送ってきて、閉じたときと止めたときに取る）。
    /// 並びが変わると、次の適用で退避し直す（構成の適用で通るときは、適用の終わりに名前を付け直す）。
    pub(super) fn changed(&mut self) {
        self.applied_preset = None;
        self.send_rack();
        self.save(false);
    }

    /// `.vst3` のバンドル（フォルダ）を渡されたら、スキャンと同じく中の実体（Contents/x86_64-win）を探して読む。
    /// 読めたら、子が付けた ID と名前と、読んだ実体のパス。
    pub(super) fn load(
        &mut self,
        path: &str,
        class_id: Option<&str>,
    ) -> Option<(String, String, String, Option<String>)> {
        let binary = scanner::resolve_binary(Path::new(path));
        let Some(binary) = binary.as_deref().and_then(Path::to_str) else {
            let _ = self.notices.send(Notice::Failed {
                command: "load_plugin",
                message: format!("VST3 の実体が見つかりません: {path}"),
            });
            return None;
        };
        log::info!("VST3 を読み込む: {binary}");
        self.settle_exit();
        match self.host.load_plugin(binary, class_id) {
            Ok(plugin) => Some((
                plugin.id,
                plugin.name,
                binary.to_owned(),
                plugin.class_id.or(class_id.map(str::to_owned)),
            )),
            Err(e) => {
                self.fail("load_plugin", e);
                None
            }
        }
    }

    pub(super) fn send_rack(&self) {
        let _ = self.notices.send(Notice::Rack(self.rack.clone()));
    }

    pub(super) fn position(&self, id: &str) -> Option<usize> {
        let index = self.rack.iter().position(|slot| slot.id == id);
        index.or_else(|| self.renamed.iter().position(|old| old == id))
    }

    pub(super) fn remove(&mut self, id: &str) {
        let Some(index) = self.position(id) else {
            return;
        };
        // 子が落ちていたら、子に聞かずに並びから外す（落ちる原因の VST を、音を出さずに外せるように）。
        let result = if self.lives(&self.rack[index]) {
            // 画面の ID は読み直す前のものかもしれないので、同じ位置の今の ID で頼む。
            let id = self.rack[index].id.clone();
            self.host.remove_plugin(&id)
        } else {
            Ok(())
        };
        match result {
            Ok(()) => {
                self.rack.remove(index);
                // 位置がずれるので、古い ID では当てない。
                self.renamed.clear();
            }
            Err(e) => self.fail("remove_plugin", e),
        }
        self.changed();
    }

    /// 並びの1つへの命令の前に、子が落ちていたら読み直す。読み直すと ID が変わるので、同じ位置の今の ID を返す。
    pub(super) fn live(&mut self, id: &str) -> Option<(usize, String)> {
        let index = self.position(id)?;
        self.recover();
        Some((index, self.rack.get(index)?.id.clone()))
    }

    /// 並びの1つを `to` の位置へ動かす（上へ・下へは隣、ドラッグは落とした位置）。
    pub(super) fn place(&mut self, id: &str, to: usize) {
        let Some((index, _)) = self.live(id) else {
            return;
        };
        let items: Vec<(String, bool)> = self
            .rack
            .iter()
            .map(|slot| (slot.id.clone(), slot.loaded))
            .collect();
        let Some(order) = rack::reordered(&items, index, to) else {
            return;
        };
        match self.host.reorder_plugins(order) {
            Ok(()) => {
                rack::place(&mut self.rack, index, to);
                self.renamed.clear();
            }
            Err(e) => self.fail("reorder_plugins", e),
        }
        self.changed();
    }

    /// 並びの1つを子へ頼み、受け付けられたら枠を書き換える（ON/OFF・ミュート・音量）。
    pub(super) fn edit(
        &mut self,
        id: &str,
        name: &'static str,
        call: impl FnOnce(&mut AudioHost, &str) -> anyhow::Result<()>,
        apply: impl FnOnce(&mut Slot),
    ) {
        let Some((index, id)) = self.live(id) else {
            return;
        };
        match call(&mut self.host, &id) {
            Ok(()) => apply(&mut self.rack[index]),
            Err(e) => self.fail(name, e),
        }
        self.changed();
    }

    /// スキャンは VST ごとに別のプロセスで調べるので時間がかかる。命令のスレッドを塞がないよう、別のスレッドで行う。
    pub(super) fn scan(&self) {
        self.catalog_in_background("gpui-scan", |root, extra| {
            scanner::scan_plugin_catalog(
                root,
                vst_host_lib::vst_host::catalog::ScanMode::Incremental,
                extra,
            )
        });
    }

    /// 読み込めなかった VST の1つだけを調べ直す。結果はスキャンと同じく一覧の全体で届く。
    pub(super) fn retry_scan(&self, path: &str) {
        log::info!("VST を調べ直します: {path}");
        let path = path.to_owned();
        self.catalog_in_background("gpui-scan-retry", move |root, extra| {
            scanner::retry_plugin_scan(root, &path, extra)
        });
    }

    fn catalog_in_background(
        &self,
        thread: &str,
        run: impl FnOnce(&Path, &[String]) -> Result<scanner::PluginCatalogView, String>
            + Send
            + 'static,
    ) {
        let root = self.root.clone();
        let notices = self.notices.clone();
        let spawned = std::thread::Builder::new()
            .name(thread.into())
            .spawn(move || {
                let result = std::fs::create_dir_all(&root)
                    .map_err(|e| e.to_string())
                    .and_then(|()| run(&root, &crate::scan_file::load(&root)))
                    .map(snapshot);
                if let Err(e) = &result {
                    log::warn!("VST のスキャンに失敗しました: {e}");
                }
                let _ = notices.send(Notice::Catalog(result));
            });
        if let Err(e) = spawned {
            let _ = self.notices.send(Notice::Catalog(Err(e.to_string())));
        }
    }
}

/// スキャンの結果を画面の形にする。
fn snapshot(catalog: scanner::PluginCatalogView) -> CatalogSnapshot {
    let candidates = catalog
        .plugins
        .into_iter()
        .map(|p| Candidate {
            name: p.name,
            vendor: p.vendor,
            category: p.sub_categories,
            path: p.path,
            class_id: p.class_id,
            version: p.version.unwrap_or_default(),
        })
        .collect();
    let failures = catalog.failures.into_iter().map(scan_failure).collect();
    CatalogSnapshot {
        candidates,
        skipped_roots: catalog.skipped_roots,
        failures,
    }
}

/// 理由は「分類: 詳しい内容」。詳しい内容が無ければ分類だけ。
fn scan_failure(failure: scanner::PluginScanFailure) -> rack::ScanFailure {
    let kind = serde_json::to_value(failure.kind)
        .ok()
        .and_then(|kind| kind.as_str().map(str::to_owned))
        .unwrap_or_default();
    rack::ScanFailure {
        name: rack::failure_name(&failure.path),
        path: failure.path,
        reason: match failure.detail {
            Some(detail) => format!("{kind}: {detail}"),
            None => kind,
        },
    }
}

/// 読めていない枠と一時除外は、子から設定を取らず保存済みの値を残す。
fn keeps_saved_state(loaded: bool) -> bool {
    !loaded
}

fn rack_bytes(rack: &[Slot]) -> anyhow::Result<Vec<u8>> {
    let requests: Vec<RestorePluginRequest> = rack.iter().map(Slot::request).collect();
    Ok(serde_json::to_vec(&requests)?)
}

/// ファイルがあるのに並びに読めない。空の並びで上書きしない。
fn rack_unreadable(path: &Path) -> bool {
    match std::fs::read(path) {
        Ok(bytes) => serde_json::from_slice::<Vec<RestorePluginRequest>>(&bytes).is_err(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
        Err(_) => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "auralyn-slots-{}-{stamp}-{name}",
            std::process::id()
        ));
        std::fs::create_dir(&dir).unwrap();
        dir
    }

    #[test]
    fn placeholders_and_held_slots_keep_the_saved_state() {
        assert!(keeps_saved_state(false));
        assert!(!keeps_saved_state(true));
    }

    #[test]
    fn a_scan_keeps_versions_and_names_failures() {
        use vst_host_lib::vst_host::catalog::FailureKind;
        let failure = |detail: Option<&str>| scanner::PluginScanFailure {
            path: "C:/VST3/Broken.vst3".into(),
            name: "Broken.vst3".into(),
            kind: FailureKind::TimedOut,
            detail: detail.map(str::to_owned),
            scanned_at: String::new(),
            attempts: 1,
        };
        let plugin = |version: Option<&str>| scanner::VstPlugin {
            name: "Comp".into(),
            path: "C:/VST3/Comp.vst3".into(),
            vendor: String::new(),
            version: version.map(str::to_owned),
            class_id: None,
            sub_categories: None,
            name_source: None,
        };
        let view = snapshot(scanner::PluginCatalogView {
            plugins: vec![plugin(Some("1.2")), plugin(None)],
            failures: vec![failure(Some("30s")), failure(None)],
            stats: Default::default(),
            generation: 1,
            recovered_from_corrupt: false,
            save_error: None,
            skipped_roots: Vec::new(),
        });
        let versions: Vec<&str> = view.candidates.iter().map(|c| c.version.as_str()).collect();
        assert_eq!(versions, ["1.2", ""]);
        assert_eq!(view.failures[0].name, "Broken");
        assert_eq!(view.failures[0].reason, "timed_out: 30s");
        assert_eq!(view.failures[1].reason, "timed_out");
    }

    #[test]
    fn unreadable_rack_is_not_treated_as_empty() {
        let dir = temp("unreadable");
        let path = dir.join(RACK_FILE);
        assert!(!rack_unreadable(&path));

        std::fs::write(&path, b"[]").unwrap();
        assert!(!rack_unreadable(&path));

        std::fs::write(&path, b"{").unwrap();
        assert!(rack_unreadable(&path));

        let slot = Slot {
            id: "a".into(),
            name: "Comp".into(),
            enabled: true,
            muted: false,
            gain: 1.0,
            loaded: false,
            child: 0,
            path: "C:/VST3/Comp.vst3".into(),
            class_id: None,
            state: Some("kept".into()),
        };
        let bytes = rack_bytes(&[slot]).unwrap();
        let saved: Vec<RestorePluginRequest> = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(saved[0].state.as_deref(), Some("kept"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
