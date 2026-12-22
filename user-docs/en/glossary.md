---
title: "Glossary"
description: "Find short definitions and details for terms used in the app."
order: 10
uiLabels: []
---

## Terms {#terms}

### Destination {#term-destination}

The purpose that uses your sound, such as streaming or calls.

It is separate from the output device and receiver confirmation.

### Virtual cable {#term-cable}

A virtual audio device that carries sound between apps.

Select paired devices for Auralyn output and receiving-app input.

### Noise reduction {#term-noise}

Processing that reduces steady noise such as fans and air conditioning.

It does not fully remove nearby speech or music. Listen for missing speech.

### Voice shaping {#term-voice}

Built-in processing that adjusts bass, volume differences and tone.

Compare before and after processing in Voice Check.

### Voice type {#term-voice-type}

The name of the tone used while shaping your voice.

The choices are Standard, Warm, and Bright. Warm keeps more low end and does not change voice pitch. This is separate from sending sound to OBS.

### VST {#term-vst}

An external plug-in that processes audio.

Manage the order on the VST page and adjust values in each editor.

Search includes the two standard folders and any folders you add. Only VST3 plugins are supported.

### Current adjustments {#term-current}

The settings you have changed in Sound right now. Some values return when the app closes unless you save them in a preset.

### Presets {#term-modes}

A named set of the VST chain, noise reduction and voice shaping for voice, or of the VST chain and each VST’s settings for listening to music. You can keep up to 10.

Switching to a preset with VSTs while audio runs is silent while the VSTs swap. See [Presets](./sound.md#modes).

### Singing mode (earlier versions) {#term-singing}

Adjustments saved for singing in an earlier version. They now live in a preset named 歌.

### Talking mode (earlier versions) {#term-talking}

Adjustments saved for talking in an earlier version. They now live in a preset named 雑談.

### Control lock {#term-lock}

A feature that protects against accidental setting changes during a performance.

Stop and emergency mute remain available.

### Monitoring {#term-monitor}

Listening to your own voice through headphones or another device.

Hearing yourself does not confirm delivery to others.

### Clipping {#term-clip}

The state when sound reaches its level limit.

Lower input or output volume and check again.

### Buffer {#term-buffer}

Temporary storage for audio processing.

A larger buffer may reduce dropouts but increases latency.

### ASIO / WASAPI {#term-drivers}

Interfaces for connecting to audio devices.

Choose a method supported by your device in settings.

### ASIO {#term-asio}

An interface that uses a supported device's dedicated driver.

Check input and output channels for your device. It does not guarantee zero latency.

### WASAPI {#term-wasapi}

The standard Windows audio interface.

Check device and sample-rate settings when using it.

### dBFS {#term-dbfs}

A digital audio level unit with a ceiling of 0 dBFS.

Levels closer to zero are louder; reaching the ceiling can cause distortion.

## Related pages {#related}

- [First setup](./setup.md#purpose)
- [Adjusting sound](./sound.md#noise-reduction)
- [Troubleshooting](./troubleshooting.md#no-sound)
