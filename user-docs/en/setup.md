---
title: "First setup"
description: "Choose how you will use it and your devices, then check the path to the receiving app."
order: 2
uiLabels: ["Setup", "What will you use it for?", "Save settings and start", "Start with this setup", "Switch to this setup", "Apply changes", "Start audio on launch", "Connection", "Running", "Start audio", "Hear my own voice", "Listen to music", "Playback source", "Bypass VST", "Input purpose", "Stream with OBS", "Calls (Discord, etc.)", "Choose ASIO in Connection", "Input channels", "Return routing", "Return to matching channels (Insert)", "Choose a microphone", "Check microphone", "Check again", "Choose an output device", "Check the connection", "Music listening", "Voice (streaming, calls)", "Switch to music listening", "Switch to streaming & calls", "Cancel", "Choose where to use your previous settings. The originals will be kept.", "This saves the current settings and stops audio. Check your devices and volume before starting again.", "Check your devices and volume before starting audio.", "Settings", "Advanced settings", "System"]
---

## What to do first {#first-steps}

When Auralyn starts, it opens the use you last chose. If audio is stopped, press “Start audio” on the top band. Audio starts by itself only if “Start audio on launch” is on in the music listening settings and Auralyn finds the same devices as last time. On a first start with no saved settings, it opens the voice use.

If earlier settings exist and the use is unknown, Auralyn shows “Choose where to use your previous settings. The originals will be kept.” Choose “Music listening” or “Voice (streaming, calls)” once. Audio stays stopped after you choose.

### For streaming and calls {#first-steps-voice}

1. Choose your microphone and output. If you have no saved connection, choose them in “Setup” on Home and press “Save settings and start”. To change them later, choose them in “Connection” on the left and press “Start audio”, or “Apply changes” while audio is running.

   In “Setup”, “Listen to music” is listed first under “What will you use it for?”. Choosing a streaming or calls use switches to the voice screens at once.
2. Check that the status on the top band says “Running”. If audio is stopped and you are not changing devices, “Start audio” on the top band starts your saved connection.
3. Check that your voice arrives by watching the input meter in OBS or your calling app. With “Hear my own voice”, check by listening.

   In OBS, the audio input capture meter moving with your voice means it arrived.

If it does not arrive, see [Others cannot hear you](./troubleshooting.md#not-received).

### For listening to music {#first-steps-music}

If you use Voicemeeter Banana's main virtual input, follow the [VAIO steps](#banana-vaio) below. For a virtual cable or another playback input, follow these steps.

1. Choose the playback input and the output you listen on. If you have no saved connection, use “Setup” on Home. To change them later, use “Connection” under “Settings”. Set your player's output to the device that feeds that input. Choose a different output for Auralyn, because sending sound back into the same virtual cable causes feedback.

   In “Setup”, choose “Listen to music”, listed first. Choosing it switches to the music screens at once. For example, if Auralyn's input is CABLE Output, send your player to CABLE Input.
2. Lower the volume on your listening device, then press “Save settings and start” in “Setup”, or “Start with this setup” in “Connection” (“Switch to this setup” while audio is running). Check that the status on the top band says “Running”.

   If audio is stopped and you are not changing devices, “Start audio” on the top band starts your saved connection.
3. Play a song, and check that the “Playback source” bar moves and you can hear the music.

   After adding a VST, press “Bypass VST” to hear the difference.

If Auralyn blocks a loop through the same virtual cable, change the output in “Connection” under “Settings”. Check for feedback paths yourself if you renamed a device or use an external mixer.

If a selected device disappears during setup, the selection clears. Reconnect the device and select it again, checking for other devices with the same name.

If there is no sound, see [No sound](./troubleshooting.md#no-sound).

### Listen through VAIO in Voicemeeter Banana {#banana-vaio}

1. Stop playback and lower the volume on your listening device. Send your player to Voicemeeter Input. Route Banana's VAIO strip to the output connected to your listening device, such as A1. Other apps using VAIO will go through the same effects.
2. In Banana's System Settings / Options, enable PATCH INSERT for both sides of VAIO. The main VAIO stereo pair is 7/8. AUX and other editions use different channel assignments.
3. On first launch, select “Listen to music”, listed first, and press “Choose ASIO in Connection”. If you already set up audio and the current use is voice, press “Switch to music listening” in “Connection” on the left and confirm. Then open “Connection” under “Settings”, open “Advanced settings”, and select ASIO and the Voicemeeter Insert Virtual ASIO driver.
4. Set “Input channels” to 7/8 and “Return routing” to “Return to matching channels (Insert)”. Check both settings before starting audio, especially if you have a saved connection.
5. Play a track quietly. If you still hear it when you mute Auralyn, stop playback and check PATCH INSERT and any other routes playing the original audio. Stop playback before quitting Auralyn, as the original audio may return at a different volume.

## Choose what to use it for {#purpose}

“Setup” is a single card that appears on Home only while there is no saved connection yet. Once audio has started, it no longer appears. To change devices after that, open “Connection” on the left for voice, or “Connection” under “Settings” for listening to music. To change between music and voice, use “Switch to music listening” in “Connection” for voice, or “Switch to streaming & calls” in “System” under “Settings” for music. The confirmation says “This saves the current settings and stops audio. Check your devices and volume before starting again.” Press the same button to continue, or “Cancel” to stay. After the switch, Auralyn shows “Check your devices and volume before starting audio.” and audio stays stopped.

1. Under “What will you use it for?”, “Listen to music” is listed first, then “Stream with OBS”, “Calls (Discord, etc.)” and “Hear my own voice”. Choosing music or a voice use switches to that workspace at once.
2. Check the suggested input and output. Choose a device if a field is empty or shows the wrong one.

“Hear my own voice” processes the microphone and plays it on headphones or speakers. To apply a VST to playback from an app, choose “Listen to music”. When listening to music, you choose a playback input (such as a virtual cable) instead of a microphone.

Music and voice keep separate volume, loud-peak protection, VST chain and presets. Switching does not unmute.

For ASIO, choose a use first, then press “Choose ASIO in Connection”. For voice, check “Input purpose” and select the input and output channels of the same ASIO driver. Listening “Connection” does not show “Input purpose”; change the use with “Switch to streaming & calls” in “System” under “Settings”. To listen to music, your player's audio must reach those inputs.

## Choose a microphone {#microphone}

1. Under “Choose a microphone”, select the microphone that will capture your voice.
2. Press “Check microphone” and speak in your normal voice. If the bar moves, sound is reaching that microphone. The check stops after up to 15 seconds and never records or plays audio. You can start without it.

   If you choose a different microphone during the check, it continues with the new one. If nothing is detected, check the mute switch on the microphone and the device you selected, then press “Check again”. Also check that Windows allows apps to access the microphone.
3. Choose ASIO devices on the Connection page. Check the input and output channel pairs there too.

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
