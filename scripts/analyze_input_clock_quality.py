"""入力クロック補正のオフライン音質解析。実機や実時間動作の評価ではない。"""
import argparse
import hashlib
import json
from pathlib import Path

import matplotlib
matplotlib.use("Agg")
import matplotlib.pyplot as plt
import numpy as np
from scipy import signal
import soundfile as sf

RATE = 48000
TONES = (100.0, 1000.0, 10000.0)


def metrics(samples, tones):
    """窓関数付き PSD 積分。基準周波数帯外はノイズと歪みの合算。"""
    rms = float(np.sqrt(np.mean(np.square(samples, dtype=np.float64))))
    peak = float(np.max(np.abs(samples)))
    frequencies, psd = signal.welch(samples, fs=RATE, axis=0, nperseg=RATE, noverlap=RATE // 2)
    psd = np.mean(psd, axis=1)
    band = (frequencies >= 20) & (frequencies <= 20000)
    result = {"rms": rms, "peak": peak}
    if tones is None:
        result["spuriousEnergy"] = None
    else:
        tone_band = np.zeros_like(band)
        for frequency in tones:
            tone_band |= np.abs(frequencies - frequency) <= 5
        spacing = float(frequencies[1] - frequencies[0])
        total = float(np.sum(psd[band]) * spacing)
        spurious = float(np.sum(psd[band & ~tone_band]) * spacing)
        result["spuriousEnergy"] = {
            "bandHz": [20, 20000], "excludedHzAroundEachTone": 5,
            "meanSquare": spurious, "totalMeanSquare": total,
            "relativeDb": float(10 * np.log10(max(spurious, 1e-30) / max(total, 1e-30))),
        }
    return result


def plot_comparison(before, after, location, path, scales):
    fig, axes = plt.subplots(2, 2, figsize=(13, 7), constrained_layout=True)
    for column, (name, samples, scale) in enumerate((("before", before, 1.0), ("after", after, scales))):
        count = len(samples)
        center = int(count * location)
        start = max(0, min(count - RATE, center - RATE // 2))
        segment = samples[start:start + RATE]
        wave_start = min(RATE // 2, max(0, len(segment) - 960))
        wave = segment[wave_start:wave_start + 960, 0]
        axes[0, column].plot(np.arange(len(wave)) / RATE * 1000, wave, linewidth=0.7)
        axes[0, column].set(title=f"{name}: waveform, {start / RATE:.2f} s segment", xlabel="segment time (ms)", ylabel="amplitude")
        frequency, psd = signal.welch(segment, fs=RATE, axis=0, nperseg=RATE)
        level = 10 * np.log10(np.maximum(np.mean(psd, axis=1), 1e-20))
        axes[1, column].semilogx(frequency[1:], level[1:])
        axes[1, column].set(xlim=(20, 20000), ylim=(-160, 0), xlabel="frequency (Hz)", ylabel="PSD (dB/Hz)", title=f"{name}: spectrum (tone scale {scale:.8f})")
        axes[1, column].grid(True, alpha=0.3)
    fig.suptitle("Independent file positions; offsets are not physical delay")
    fig.savefig(path, dpi=130)
    plt.close(fig)


def main():
    parser = argparse.ArgumentParser(description="Offline audio quality analysis; no physical-device or real-time claim.")
    parser.add_argument("--input", required=True, type=Path, help="Rust example output directory")
    parser.add_argument("--output", required=True, type=Path, help="new analysis directory; parent must exist")
    args = parser.parse_args()
    source = args.input
    stats = json.loads((source / "stats.json").read_text(encoding="utf-8"))
    digest = hashlib.sha256((source / "raw-input.f32").read_bytes()).hexdigest()
    if digest != stats["inputSha256"]:
        raise ValueError("raw input SHA256 does not match stats.json")
    before, brate = sf.read(source / "before.wav", dtype="float32", always_2d=True)
    after, arate = sf.read(source / "after.wav", dtype="float32", always_2d=True)
    if brate != RATE or arate != RATE or before.shape[1] != 2 or after.shape[1] != 2:
        raise ValueError("both WAV files must be stereo 48 kHz")
    if not np.isfinite(before).all() or not np.isfinite(after).all():
        raise ValueError("nonfinite WAV samples")
    if hashlib.sha256(before.astype("<f4", copy=False).tobytes()).hexdigest() != digest:
        raise ValueError("before.wav does not match raw-input.f32")
    after_digest = hashlib.sha256((source / "after.f32").read_bytes()).hexdigest()
    if hashlib.sha256(after.astype("<f4", copy=False).tobytes()).hexdigest() != after_digest:
        raise ValueError("after.wav does not match after.f32")
    # 始端過渡と末尾を省いた各ファイルの範囲を使用する。物理的な時刻合わせではない。
    before_start = RATE
    after_start = int(stats["prefillFrames"]) + RATE
    before_steady = before[before_start:-RATE]
    after_steady = after[after_start:-RATE]
    if min(len(before_steady), len(after_steady)) < RATE:
        raise ValueError("at least three seconds plus prefill are required for analysis")
    scale = float(stats["expectedAnalogFrequencyScale"])
    multitone = stats["inputKind"] == "multitone"
    before_metrics = metrics(before_steady, TONES if multitone else None)
    after_metrics = metrics(after_steady, [f * scale for f in TONES] if multitone else None)
    late_frames = min(10 * RATE, len(before_steady), len(after_steady))
    late_before = metrics(before_steady[-late_frames:], TONES if multitone else None)
    late_after = metrics(after_steady[-late_frames:], [f * scale for f in TONES] if multitone else None)
    if min(before_metrics["rms"], after_metrics["rms"]) <= 0:
        raise ValueError("level matching requires nonzero steady RMS in both files")
    after_match_gain = before_metrics["rms"] / after_metrics["rms"]
    matched_peak = max(float(np.max(np.abs(before))), float(np.max(np.abs(after))) * after_match_gain)
    common_gain = min(1.0, 0.99 / matched_peak) if matched_peak else 1.0
    args.output.mkdir(exist_ok=False)
    sf.write(args.output / "before-listen.wav", before * common_gain, RATE, subtype="FLOAT")
    sf.write(args.output / "after-listen.wav", after * (after_match_gain * common_gain), RATE, subtype="FLOAT")
    for name, location in (("beginning", 0.1), ("middle", 0.5), ("end", 0.9)):
        plot_comparison(before_steady, after_steady, location, args.output / f"{name}.png", scale)
    result = {
        "scope": "offline model; not physical audio, real-time performance, or acceptance",
        "inputSha256": digest, "afterSha256": after_digest, "ppm": stats["ppm"], "inputKind": stats["inputKind"],
        "measurement": "independent file regions excluding first/last second; controller transients may remain; offsets are not physical latency; spurious is not a listening-quality verdict",
        "beforeExcludedStartFrames": before_start, "afterExcludedStartFrames": after_start,
        "excludedEndFrames": RATE, "before": before_metrics, "after": after_metrics,
        "lateRegion": {"frames": late_frames, "before": late_before, "after": late_after,
                       "controllerConvergenceVerified": False},
        "expectedAfterToneHz": [f * scale for f in TONES] if multitone else None,
        "levelMatch": {"afterGainBeforeCommonAttenuation": after_match_gain, "commonGain": common_gain,
                       "beforeFinalGain": common_gain, "afterFinalGain": after_match_gain * common_gain,
                       "peakLimit": 0.99},
        "prefillFrames": stats["prefillFrames"], "startedUnderflowFrames": stats["startedUnderflowFrames"],
        "droppedFrames": stats["droppedFrames"], "flushRecorded": stats["flushRecorded"],
    }
    (args.output / "analysis.json").write_text(json.dumps(result, ensure_ascii=False, indent=2, allow_nan=False) + "\n", encoding="utf-8")


if __name__ == "__main__":
    main()
