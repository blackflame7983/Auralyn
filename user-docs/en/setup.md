---
title: "First setup"
description: "Choose how you will use it and your devices, then check the path to the receiving app."
order: 2
uiLabels: ["Setup", "What will you use it for?", "Save settings and start", "Connection", "Running", "Start audio", "Hear my own voice", "Listen to music", "Playback source", "Bypass VST", "Input purpose", "Stream with OBS", "Calls (Discord, etc.)", "Choose ASIO and others on the Connect page", "Choose a microphone", "Choose an output device", "Check the connection"]
---

## What to do first {#first-steps}

### For streaming and calls {#first-steps-voice}

1. When you start Auralyn for the first time, Home shows “Setup”. Choose your use under “What will you use it for?”, check the microphone and output, and press “Save settings and start”. To change devices later, open “Connection” on the left.
2. If the status on the top band says “Running”, audio is already on. If it is stopped, press “Start audio” on the top band.
3. In OBS, the audio input capture meter moving with your voice means it arrived. In a calling app, check its input meter. With “Hear my own voice”, check by hearing your voice.

If it does not arrive, see [Others cannot hear you](./troubleshooting.md#not-received).

### For listening to music {#first-steps-music}

1. In the “Setup” shown on first start, choose “Listen to music” as the use, choose the playback input and the listening device, and press “Save settings and start”. To change devices later, open “Connection” on the left.
2. If the status on the top band says “Running”, audio is already on. If it is stopped, press “Start audio” on the top band.
3. Play a song in your music app. If you hear it on your own headphones or speakers and the “Playback source” bar on the right of the screen moves, sound is coming in. When you have added a VST, press “Bypass VST” to compare; if the sound changes, the VST is applied.

If there is no sound, see [No sound](./troubleshooting.md#no-sound).

## Choose what to use it for {#purpose}

“Setup” is a single card that appears on Home only while there is no saved connection yet. Once audio has started, it no longer appears. To change the use or devices after that, choose “Input purpose” and the devices again in “Connection” on the left.

1. Under “What will you use it for?”, choose “Stream with OBS”, “Calls (Discord, etc.)”, “Hear my own voice” or “Listen to music”.
2. Auralyn then picks a likely microphone and output. Change them if they are wrong.

“Hear my own voice” processes the microphone and plays it on headphones or speakers. To apply a VST to playback from an app, choose “Listen to music”. When listening to music, you choose a playback input (such as a virtual cable) instead of a microphone.

For ASIO devices, press “Choose ASIO and others on the Connect page” and choose them on the Connection page.

## Choose a microphone {#microphone}

1. Under “Choose a microphone”, select the microphone that will capture your voice.
2. Choose ASIO devices on the Connection page. Check the input and output channel pairs there too.

## Choose an output {#output}

1. For “Hear my own voice”, select headphones or speakers under “Choose an output device”.
2. For a virtual cable route, select CABLE Input as Auralyn's output and CABLE Output as the receiving app's input.
3. Once the microphone and output are chosen, you can press “Save settings and start”.

## Confirm reception {#confirmation}

1. Speak into the microphone to check audio.
2. Check the input meter and listen in OBS or your calling app too.

Finishing setup does not necessarily confirm reception. After you start, “Check the connection” on Home lets you record each check in turn. Use the OBS test tone only when it cannot reach a stream, recording or call.

## Related pages {#related}

- [Send audio to OBS](./obs.md#connect)
- [Use audio in calls](./discord.md#connect)
- [Troubleshooting](./troubleshooting.md#no-sound)
