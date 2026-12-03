//! 各段が下げた量の読み。ホームの「声の通り道」（DESIGN.md 10.5）と、音づくりの「いまの効き」（10.9）が使う。
//! ゲージはメーターと同じ係数で届いた量へ寄せ、文字には一番強い量を保って出す。時刻は引数で受ける。

use std::time::{Duration, Instant};

use crate::meter;

/// 文字に出す、一番強く下げた量を保つ時間。送信ごとの細かい揺れで数字が読めなくならないようにする。
pub const HOLD: Duration = Duration::from_millis(800);

/// 保つ時間の区切り（ms）。区切りごとに一番強い量と、それを受けた時刻を持つ。
const SLICE_MS: u128 = 100;
/// 区切りの数。保つ時間の区切りに、期限の境目にまたがる1つを足す。
const SLICES: usize = (HOLD.as_millis() / SLICE_MS) as usize + 1;

/// 「声を守っています」を点けておく時間。発声の判定は 16ms の送信ごとに変わり、音節の切れ目
/// （おおむね 50〜200ms）でも外れるので、それより長く保って灯りを瞬かせない。
/// 話し終えてから消えるまでは、UI の動きの上限 300ms（DESIGN.md 5.6）に収める。
pub const GUARD_HOLD: Duration = Duration::from_millis(250);

/// ゲージの右端（dB）。左端の 0 から、この量までを等間隔で描く。
pub const GAUGE_RANGE_DB: f32 = 20.0;
/// ゲージに引く目盛り（dB）。
pub const GAUGE_TICKS_DB: [f32; 2] = [6.0, 12.0];

/// ゲージが届いた量にこれより近づいたら、そろえて止める（dB）。描き直しを終わらせるため。
const SETTLE_DB: f32 = 0.05;

/// 段の表示。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shown {
    Off,
    On,
    /// いま下げている量（dB、1 以上の整数）。
    Down(u32),
    /// いま下げている量（0.1 dB を 1 とした数、1 以上）。配信の最大音量を抑えるの行だけ（[`shown_tenths`]）。
    DownTenths(u32),
}

impl Shown {
    /// 見せる文字。下げた量は「−6 dB」「−0.4 dB」と負号「−」で書く。OFF・ON は文言カタログの語を受け取る。
    pub fn text(self, off: &str, on: &str) -> String {
        match self {
            Shown::Off => off.to_owned(),
            Shown::On => on.to_owned(),
            Shown::Down(db) => format!("\u{2212}{db} dB"),
            Shown::DownTenths(tenths) => format!("\u{2212}{}.{} dB", tenths / 10, tenths % 10),
        }
    }
}

/// `held` は `Stage::held`（止まっている間は `None`）。四捨五入して 1 dB に届かない量は出さない。
pub fn shown(on: bool, held: Option<f32>) -> Shown {
    if !on {
        return Shown::Off;
    }
    match held.map(f32::round) {
        Some(db) if db >= 1.0 => Shown::Down(db as u32),
        _ => Shown::On,
    }
}

/// 配信の最大音量を抑える（true-peak 制限）の行の表示。行は ON で効いている間だけ出すので OFF は無い。
/// 天井の近くでは 1 dB 未満しか抑えないことが多く、整数の dB では ON とだけ出て量が読めないので、
/// カードの「いま抑えている量」と同じ 0.1 dB 刻みで出す。0.1 dB に届かない量は ON とだけ出す。
pub fn shown_tenths(amount_db: f32) -> Shown {
    // カードの書き方（`number::fixed(db, 1)`）と同じ桁にする。f32 の 10 倍は f64 で誤差なく表せるので、
    // 偶数への丸めが書式の丸めと一致する。
    match (f64::from(amount_db) * 10.0).round_ties_even() {
        tenths if tenths >= 1.0 => Shown::DownTenths(tenths as u32),
        _ => Shown::On,
    }
}

/// 下げた量（dB）の、ゲージでの位置（0〜1）。
pub fn gauge_position(amount_db: f32) -> f32 {
    (amount_db / GAUGE_RANGE_DB).clamp(0.0, 1.0)
}

/// 1つの段が下げた量。
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Stage {
    /// 最後に届いた量（dB、0 以上）。届かない・測れない間は 0。
    target: f32,
    /// ゲージに描く量。
    gauge: f32,
    /// 区切りを数え始めた時刻（最初に量を受けた時刻）。
    origin: Option<Instant>,
    /// 区切りごとの一番強い量と、それを最後に受けた時刻。区切りの番号の剰余の位置に置く。
    /// 量ごとに受けた時刻から [`HOLD`] 保つので、途中の強い量を後の弱い量で落とさない。
    /// 同じ区切りで一番強い量より後に受けた弱い量は、一番強い量と一緒に消える（最大 1 区切り早い）。
    strongest: [Option<(f32, Instant)>; SLICES],
}

impl Stage {
    /// `gain_db` は段が掛けたゲイン（dB、負が下げた）。段が働いていない・無音で測れないときは `None`。
    fn receive(&mut self, gain_db: Option<f32>, now: Instant) {
        let amount = gain_db.filter(|db| db.is_finite()).map(|db| (-db).max(0.0));
        self.target = amount.unwrap_or(0.0);
        let Some(amount) = amount else {
            return;
        };
        let origin = *self.origin.get_or_insert(now);
        let slice = |at: Instant| at.saturating_duration_since(origin).as_millis() / SLICE_MS;
        let current = slice(now);
        let kept = &mut self.strongest[(current % SLICES as u128) as usize];
        if !kept.is_some_and(|(held, at)| slice(at) == current && held > amount) {
            *kept = Some((amount, now));
        }
    }

    /// メーターのバーと同じ係数（強まるとき 0.8、弱まるとき 0.4）で、届いた量へ寄せる。
    fn advance(&mut self) {
        let rate = if self.target > self.gauge { 0.8 } else { 0.4 };
        let next = self.gauge + (self.target - self.gauge) * rate;
        self.gauge = if (self.target - next).abs() < SETTLE_DB {
            self.target
        } else {
            next
        };
    }

    /// ゲージに描く量（dB、0 以上）。
    pub fn gauge(&self) -> f32 {
        self.gauge
    }

    /// 文字に出す量（dB）。直前 [`HOLD`] に受けた一番強い量で、何も無ければ `None`。
    /// 期限は読む時点で見る（無音ではエンジンが送らなくなり、次の受信が来ないため）。
    pub fn held(&self, now: Instant) -> Option<f32> {
        self.strongest
            .iter()
            .flatten()
            .filter(|&&(_, at)| now.saturating_duration_since(at) < HOLD)
            .map(|&(amount, _)| amount)
            .reduce(f32::max)
    }
}

/// 描いている形。`tick` で前と比べ、変わったときだけ描き直す。
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Drawn {
    gauges: [f32; 3],
    /// 文字は整数の dB で出すので、四捨五入した値で比べる。
    held: [Option<f32>; 3],
    speaking: bool,
}

/// 3つの段（ノイズ低減・声を整える・大きな音を抑える）が下げた量と、話しているか。
/// 音声が流れている間だけ受け、止めたら空に戻す（`Meter` と同じ）。
#[derive(Clone, Copy, Debug, Default)]
pub struct Reductions {
    pub noise: Stage,
    pub voice: Stage,
    pub peak: Stage,
    running: bool,
    received_at: Option<Instant>,
    /// 声を守る条件の間に、最後に「話している」と届いた時刻。
    speech_at: Option<Instant>,
    drawn: Drawn,
}

impl Reductions {
    pub fn start(&mut self) {
        *self = Self {
            running: true,
            ..Self::default()
        };
    }

    pub fn stop(&mut self) {
        *self = Self::default();
    }

    /// `gains` は各段が掛けたゲイン（dB、段の順）。`speech` はノイズ低減の前の音の発声の判定で、
    /// 声向けの処理を通していないあいだは `None`。`guarding` は、いまノイズ低減と声を守るが ON か
    /// （エンジンが抑制を弱める条件の設定の側、[`guard`]）。発声は `guarding` の間に届いたものだけを
    /// 灯りの保持に数え、条件が外れた・`None` のときは保持を捨てる（ON にした直後に OFF の間の発声で灯さない）。
    pub fn receive(
        &mut self,
        gains: [Option<f32>; 3],
        speech: Option<bool>,
        guarding: bool,
        now: Instant,
    ) {
        if !self.running {
            return;
        }
        for (stage, gain) in self.stages().into_iter().zip(gains) {
            stage.receive(gain, now);
        }
        match speech.filter(|_| guarding) {
            Some(true) => self.speech_at = Some(now),
            Some(false) => {}
            None => self.speech_at = None,
        }
        self.received_at = Some(now);
    }

    /// 描画の周期ごとに進める。ゲージ・文字・灯りのどれかが変わったら `true`。
    pub fn tick(&mut self, now: Instant) -> bool {
        // 無音でエンジンが送らなくなったときも、メーターの更新停止と同じ1秒で、届いた量を 0 とみなす。
        if self
            .received_at
            .is_some_and(|at| now.saturating_duration_since(at) >= meter::TIMEOUT)
        {
            self.received_at = None;
            for stage in self.stages() {
                stage.target = 0.0;
            }
        }
        for stage in self.stages() {
            stage.advance();
        }
        let stages = [self.noise, self.voice, self.peak];
        let drawn = Drawn {
            gauges: stages.map(|stage| stage.gauge),
            held: stages.map(|stage| stage.held(now).map(f32::round)),
            speaking: self.speaking(now),
        };
        std::mem::replace(&mut self.drawn, drawn) != drawn
    }

    /// いま話している（声を守る条件の間の最後の発声から [`GUARD_HOLD`] の内）。
    pub fn speaking(&self, now: Instant) -> bool {
        self.speech_at
            .is_some_and(|at| now.saturating_duration_since(at) < GUARD_HOLD)
    }

    fn stages(&mut self) -> [&mut Stage; 3] {
        [&mut self.noise, &mut self.voice, &mut self.peak]
    }
}

/// 「声を守る」の灯り。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Guard {
    /// 出さない（ノイズ低減か声を守るが OFF）。
    Hidden,
    /// 声を守るは ON だが、いま話していない。
    Waiting,
    /// 話していて、ノイズ低減の抑制を弱めている。エンジン（`noise_control` の `begin_block`）と同じ条件で
    /// 届いた発声から [`GUARD_HOLD`] 点けておく表示の保持なので、エンジンが弱めるのをやめても少し残る。
    Protecting,
}

pub fn guard(noise_on: bool, voice_guard: bool, speaking: bool) -> Guard {
    match (noise_on && voice_guard, speaking) {
        (false, _) => Guard::Hidden,
        (true, false) => Guard::Waiting,
        (true, true) => Guard::Protecting,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRAME: Duration = Duration::from_millis(16);

    fn running() -> (Reductions, Instant) {
        let mut reductions = Reductions::default();
        reductions.start();
        (reductions, Instant::now())
    }

    fn noise(gain_db: Option<f32>) -> [Option<f32>; 3] {
        [gain_db, None, None]
    }

    #[test]
    fn off_wins_and_small_amounts_read_as_on() {
        assert_eq!(shown(false, Some(12.0)), Shown::Off);
        assert_eq!(shown(true, None), Shown::On);
        assert_eq!(shown(true, Some(0.4)), Shown::On);
        assert_eq!(shown(true, Some(0.6)), Shown::Down(1));
        assert_eq!(shown(true, Some(6.4)), Shown::Down(6));
    }

    /// 配信の最大音量を抑えるは天井の近くで 1 dB 未満しか抑えないことが多いので、0.1 dB 刻みで読める。
    #[test]
    fn true_peak_amounts_read_to_a_tenth_of_a_db() {
        let text = |db: f32| shown_tenths(db).text("OFF", "ON");
        assert_eq!(text(0.4), "\u{2212}0.4 dB");
        assert_eq!(text(1.36), "\u{2212}1.4 dB");
        assert_eq!(text(12.0), "\u{2212}12.0 dB");
        assert_eq!(text(0.04), "ON", "0.1 dB に届かない量");
        assert_eq!(text(0.0), "ON");
        assert_eq!(text(f32::NAN), "ON");
        // カードの「いま抑えている量」と同じ桁に丸める（ちょうど半分の量も）。
        for db in [0.25, 0.45, 0.95, 1.25, 2.65] {
            assert_eq!(
                text(db),
                format!("\u{2212}{} dB", crate::number::fixed(db, 1))
            );
        }
        // ほかの段は整数の dB のまま。
        assert_eq!(shown(true, Some(1.36)).text("OFF", "ON"), "\u{2212}1 dB");
        assert_eq!(shown(false, Some(1.36)).text("OFF", "ON"), "OFF");
    }

    #[test]
    fn hold_keeps_the_strongest_until_it_expires() {
        let (mut r, start) = running();
        r.receive(noise(Some(-6.0)), None, true, start);
        let at = start + Duration::from_millis(100);
        r.receive(noise(Some(-2.0)), None, true, at);
        assert_eq!(r.noise.held(at), Some(6.0));
        let at = start + Duration::from_millis(200);
        r.receive(noise(Some(-9.0)), None, true, at);
        assert_eq!(r.noise.held(at), Some(9.0));
        let at = start + Duration::from_millis(200) + HOLD;
        r.receive(noise(Some(-2.0)), None, true, at);
        assert_eq!(r.noise.held(at), Some(2.0));
    }

    /// 途中の強い量は、より強い量が切れたあとも自分の期限まで残る（後の弱い量で落とさない）。
    #[test]
    fn hold_keeps_a_middle_peak_after_a_stronger_one_expires() {
        let (mut r, start) = running();
        let ms = |ms| start + Duration::from_millis(ms);
        r.receive(noise(Some(-12.0)), None, true, start);
        r.receive(noise(Some(-8.0)), None, true, ms(400));
        assert_eq!(r.noise.held(ms(400)), Some(12.0));
        r.receive(noise(Some(-2.0)), None, true, ms(800));
        assert_eq!(
            r.noise.held(ms(800)),
            Some(8.0),
            "12 dB は切れ、8 dB は残る"
        );
        assert_eq!(r.noise.held(ms(1199)), Some(8.0));
        assert_eq!(r.noise.held(ms(1200)), Some(2.0));
        assert_eq!(r.noise.held(ms(1600)), None);
    }

    #[test]
    fn hold_reads_a_gain_above_zero_as_no_reduction_and_drops_a_stopped_stage() {
        let (mut r, start) = running();
        r.receive(noise(Some(3.0)), None, true, start);
        assert_eq!(r.noise.held(start), Some(0.0));
        r.receive(noise(Some(f32::NAN)), None, true, start + HOLD);
        assert_eq!(r.noise.held(start + HOLD), None);
        r.receive(noise(None), None, true, start + HOLD * 2);
        assert_eq!(r.noise.held(start + HOLD * 2), None);
    }

    /// 無音ではエンジンがレベルを送らなくなるので、次の受信を待たずに読む時点で期限を見る。
    #[test]
    fn a_held_amount_expires_when_no_more_levels_arrive() {
        let (mut r, start) = running();
        r.receive(noise(Some(-6.0)), None, true, start);
        assert_eq!(r.noise.held(start + Duration::from_millis(100)), Some(6.0));
        assert_eq!(r.noise.held(start + HOLD), None);
    }

    #[test]
    fn a_missing_stage_waits_for_the_hold_before_clearing() {
        let (mut r, start) = running();
        r.receive(noise(Some(-4.0)), None, true, start);
        let at = start + Duration::from_millis(100);
        r.receive(noise(None), None, true, at);
        assert_eq!(r.noise.held(at), Some(4.0));
        r.receive(noise(None), None, true, start + HOLD);
        assert_eq!(r.noise.held(start + HOLD), None);
    }

    #[test]
    fn the_gauge_moves_toward_the_amount_with_the_meter_rates() {
        let (mut r, start) = running();
        r.receive([Some(-10.0), Some(-5.0), None], None, true, start);
        assert!(r.tick(start));
        assert!((r.noise.gauge() - 8.0).abs() < 1e-4, "強まるときは 0.8");
        assert!((r.voice.gauge() - 4.0).abs() < 1e-4);
        assert_eq!(r.peak.gauge(), 0.0);
        r.receive([Some(0.0), Some(-5.0), None], None, true, start + FRAME);
        r.tick(start + FRAME);
        assert!((r.noise.gauge() - 4.8).abs() < 1e-4, "弱まるときは 0.4");
    }

    #[test]
    fn the_gauge_settles_and_stops_asking_for_redraws() {
        let (mut r, start) = running();
        r.receive(noise(Some(-10.0)), None, true, start);
        let mut at = start;
        for _ in 0..20 {
            r.tick(at);
            at += FRAME;
        }
        assert_eq!(r.noise.gauge(), 10.0);
        // 保つ時間が過ぎても、届き続けていれば文字は変わらない。
        let later = start + HOLD * 2;
        r.receive(noise(Some(-10.0)), None, true, later);
        r.tick(later);
        assert!(!r.tick(later + FRAME));
    }

    #[test]
    fn levels_that_stop_arriving_fall_to_zero_after_a_second() {
        let (mut r, start) = running();
        r.receive(noise(Some(-10.0)), None, true, start);
        let mut at = start;
        while at < start + meter::TIMEOUT - FRAME {
            r.tick(at);
            at += FRAME;
        }
        assert_eq!(r.noise.gauge(), 10.0, "1秒までは最後の量を描く");
        let mut at = start + meter::TIMEOUT;
        for _ in 0..30 {
            r.tick(at);
            at += FRAME;
        }
        assert_eq!(r.noise.gauge(), 0.0);
        assert_eq!(r.noise.held(at), None);
        assert!(!r.tick(at), "0 に着いたら描き直さない");
    }

    #[test]
    fn stopping_clears_and_ignores_late_levels() {
        let (mut r, start) = running();
        r.receive(noise(Some(-10.0)), Some(true), true, start);
        r.tick(start);
        r.stop();
        r.receive(noise(Some(-10.0)), Some(true), true, start + FRAME);
        r.tick(start + FRAME);
        assert_eq!(r.noise.gauge(), 0.0);
        assert_eq!(r.noise.held(start + FRAME), None);
        assert!(!r.speaking(start + FRAME));
    }

    #[test]
    fn speech_keeps_the_lamp_on_for_a_short_hold() {
        let (mut r, start) = running();
        r.receive(noise(None), Some(true), true, start);
        assert!(r.tick(start), "点いたら描き直す");
        // 音節の切れ目（話していない判定）では消さない。
        let gap = start + Duration::from_millis(100);
        r.receive(noise(None), Some(false), true, gap);
        assert!(r.speaking(gap + Duration::from_millis(100)));
        r.tick(gap);
        assert!(!r.speaking(start + GUARD_HOLD));
        assert!(r.tick(start + GUARD_HOLD), "消えたら描き直す");
        r.receive(noise(None), None, true, start + GUARD_HOLD);
        assert!(!r.speaking(start + GUARD_HOLD));
    }

    /// 声を守る条件（ノイズ低減と声を守るが ON）の外で届いた発声は数えない。発声をやめてすぐ ON にしても、
    /// 抑制を弱めていない間の発声で灯さない。条件が外れたら、戻しても前の発声で灯さない。
    #[test]
    fn speech_counts_only_while_the_guard_condition_holds() {
        let (mut r, start) = running();
        r.receive(noise(None), Some(true), false, start);
        assert!(!r.speaking(start));
        let on = start + Duration::from_millis(100);
        r.receive(noise(None), Some(false), true, on);
        assert!(!r.speaking(on), "OFF の間の発声で灯さない");
        r.receive(noise(None), Some(true), true, on);
        assert!(r.speaking(on));
        let off = on + FRAME;
        r.receive(noise(None), Some(false), false, off);
        r.receive(noise(None), Some(false), true, off + FRAME);
        assert!(!r.speaking(off + FRAME), "OFF にしたら保持を捨てる");
    }

    #[test]
    fn leaving_the_voice_path_drops_the_lamp_hold() {
        let (mut r, start) = running();
        r.receive(noise(None), Some(true), true, start);
        r.receive(noise(None), None, true, start + FRAME);
        assert!(!r.speaking(start + FRAME));
    }

    #[test]
    fn the_lamp_lights_only_while_both_switches_are_on_and_someone_speaks() {
        assert_eq!(guard(true, true, true), Guard::Protecting);
        assert_eq!(guard(true, true, false), Guard::Waiting);
        assert_eq!(guard(false, true, true), Guard::Hidden);
        assert_eq!(guard(true, false, true), Guard::Hidden);
    }

    #[test]
    fn the_gauge_spans_zero_to_twenty_db() {
        assert_eq!(gauge_position(0.0), 0.0);
        assert!((gauge_position(10.0) - 0.5).abs() < 1e-6);
        assert_eq!(gauge_position(30.0), 1.0);
        assert_eq!(gauge_position(-3.0), 0.0);
    }
}
