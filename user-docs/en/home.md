---
title: "Home overview"
description: "Understand live status, volume and entry points for checks."
order: 5
uiLabels: ["Connection", "Setup", "Running", "Audio stopped", "Stopped", "Start audio", "Stop", "Stop Auralyn’s audio", "Quit Auralyn", "Voice Check", "Locked", "VST muted", "Voice path", "Noise reduction", "Shape voice", "VST", "Reduce loud peaks", "Microphone", "Waiting for level updates", "Silent", "Output", "Peak", "A bit low", "In range", "Too loud", "Voice flow", "Before", "After", "Sound", "Presets", "Open VST page", "No VSTs yet", "Broadcast mix", "Finish broadcast audio with VST", "Check the connection", "Change devices", "Set up microphone and output", "Refresh status", "What will you use it for?", "Stream with OBS", "Calls (Discord, etc.)", "Other apps", "Hear my own voice", "Check at the destination", "Check the listening output", "OBS", "Settings", "Help", "Location", "Game audio and microphone input", "Destination input or source name", "Target OBS source name", "Settings changed", "Check again", "Emergency mute", "Mic volume", "Output volume", "Bypass VST", "Lock controls", "Unmute", "At 0%: reset to 100%", "Sound flow", "Playback source", "Source volume", "Switch to music listening", "Switch to streaming & calls", "Save & manage", "Restore previous", "VST bypassed (peak protection unchanged)", "Home", "Effects", "Connection settings", "General", "No playback source or output chosen yet", "Comparing with original", "Visuals", "Aurora and waveform visuals", "Open Effects", "Sound path", "Start audio on launch", "System"]
---

This page separates the home overview for streaming and calls from the overview for listening to music. Which overview you see follows the use that is open. When Auralyn starts, it opens the last use. Audio stays stopped unless “Start audio on launch” is on for listening to music. Streaming and calls never start audio on launch. For voice, the left rail is “Home”, “Sound”, “VST”, “Connection” and “Settings”. For listening to music, it is “Home”, “Effects” and “Settings”. Both have “Help” at the bottom. To change uses, press “Switch to music listening” in “Connection” on the left for voice, or “Switch to streaming & calls” in “System” under “Settings” for music.

When you start Auralyn for the first time (no saved connection yet), Home shows only “Setup”. See [First setup](./setup.md#first-steps).

## Streaming and calls {#for-voice}

### Current status (see whether your voice is coming through) {#stage}

Check the current status on the band at the top of the screen. From the left, the band shows the status chip (“Running”, “Audio stopped” and so on; “Stopped” when listening to music), the time since audio started, the [preset](./sound.md#modes) chip, the audio path, the Voice Check button, and the start and stop button. The band stays in the same place on every page, at any window width.

The audio path shows the microphone and output names joined by an arrow (microphone name → output name). When it does not fit, the end is left off. The full path appears when you hover. While audio is stopped, the band shows the path that the next start will use, dimmed.

Audio is stopped right after launch and after you switch uses. While audio is stopped, the button says “Start audio”. While audio is running, it says “Stop”. Hovering over “Stop” shows “Stop Auralyn’s audio”. Stopping does not quit the app. When the notification area icon is available, closing the window with × hides Auralyn there, and the audio keeps running. To quit, choose “Quit Auralyn” from the notification area icon. The next launch restores the window’s place and size, moving it into view if your displays have changed.

The headphones button opens “Voice Check”. The preset chip shows the current preset's name, and pressing it opens the list to switch. The chip keeps the same width whatever the name. While controls are locked, the band shows a “Locked” chip. When a VST is muted, the band shows a “VST muted” chip. Press it to open that VST.

Below the band, “Voice path” spans the full width. From the microphone to the destination, it lists the stages in order: “Noise reduction”, “Shape voice”, “VST” and “Reduce loud peaks”. Each stage shows ON/OFF and, while audio is running, how much it is lowering the level right now (such as −6 dB). The VST stage shows how many VSTs are passing and how many are in the chain (such as 2/3). Press a stage to open its page, and change ON/OFF and strength there. A stage whose state has not been read yet shows a dash (—) instead of a value.

### Microphone and output meters (check the level) {#meters}

The meters are in the column on the right of the screen. Under “Microphone”, the name of the microphone in use and the bar for incoming sound appear.

The bar's scale runs from −60 dBFS to 0 dBFS. The part above −6 dBFS turns yellow, and it turns red when it reaches the limit. When audio is stopped, waiting or silent, the bar keeps its size and position and shows “Audio stopped”, “Waiting for level updates” or “Silent” inside it.

“Output” shows the output device's name and a number labeled “Peak”. The number is the output peak held for a while. While audio is stopped, it shows a dash (—). While sound is flowing and the output is not muted, one of “A bit low”, “In range” or “Too loud” appears next to “Output”.

Moving meters do not confirm that others can hear you. Check that in [Check the connection](#audio-check).

### Voice flow {#flow}

“Voice flow” overlays the level before and after processing on a single band. The legend reads “Before”, “After” and “In range”. “In range” is the comfortable level for speech, shaded lightly behind the band. Do not use it to read the level you send to the stream.

When sound is coming in, it draws the waveform and the legend. When the input is silent, it draws a flat waveform and the legend without any words. While audio is stopped and until the first values arrive after start, the whole band is hidden. Once values have arrived, the band stays until audio stops, even while waiting or when updates stop, and it freezes the last waveform.

### Sound adjustments (shape noise and voice) {#sound}

Noise reduction and voice shaping are not changed on Home. Press a stage in “Voice path”, or open “Sound” on the left, to adjust it. Sound is divided into “Noise reduction”, “Shape voice”, “Reduce loud peaks”, “Presets” and “Voice Check”.

“Noise reduction” is for steady noise such as fans and air conditioning, and it does not fully remove conversations or background music. Adjust your voice with “Shape voice” or a VST, and listen in “Voice Check”. The steps are in [Adjusting sound](./sound.md#noise-reduction).

The “VST” card on Home lists your VSTs in the order the sound passes through them. Each row lets you pass or skip the VST and edit it. To add or reorder VSTs, open the VST page with “Open VST page”. When there are none yet, it says “No VSTs yet”.

Below it are the “Broadcast mix” and “Finish broadcast audio with VST” cards. Use them to send accompaniment or background music through a broadcast output separate from your own monitor.

### Check the connection (see whether it gets through) {#audio-check}

The “Check the connection” card records that you have checked the sound settings, Voice Check and the destination. The card starts folded. It starts open when audio is not running (stopped, not configured or failed), when the status cannot be read, or when you have not chosen a use yet.

“Change devices” at the top of the card opens the Connection page. Only when something is wrong, “Set up microphone and output” or “Refresh status” appears to its right.

Under “What will you use it for?”, choose “Stream with OBS”, “Calls (Discord, etc.)”, “Other apps” or “Hear my own voice”. After you choose, while audio is running and the output is neither muted nor at 0%, a button for the next thing to check appears (“Sound”, “Voice Check” or “Check at the destination”, or “Check the listening output” for “Hear my own voice”), with a checkbox to tick once you have checked it. “Check at the destination” opens “OBS” in “Settings” for OBS, and “Help” for the other uses.

After you choose a use, you can also choose “Location” and “Game audio and microphone input”. You can note the input or source name selected on the receiving side in “Destination input or source name” (“Target OBS source name” for OBS).

The records last only for this session. When you change or stop the sound or output settings, they go back to “Settings changed”. When you change the sound in a VST editor or with hardware knobs, press “Check again”.

Checking your own voice locally is separate from checking that it reaches the stream or call. A checkbox records that you checked; it does not mean the app confirmed that the sound arrived.

### Live controls on the right of the screen (stop or compare the sound) {#output-volume}

The column on the right of the screen appears on every page. From the top, it shows “Emergency mute”, “Microphone” with “Mic volume”, “Output” with “Output volume”, “Bypass VST” and “Lock controls”.

Use “Output volume” to adjust the level. To stop the sound immediately, use “Emergency mute” in the same column. Press a volume value to type a number. Double-click to reset it to 100%.

While muted, “Unmute” appears next to “Output”. Press it to unmute without changing the volume. If the volume is 0%, the output stays silent. Raise “Output volume” gradually to start quietly. Choose “At 0%: reset to 100%” only if you want full volume. Switching uses does not unmute.

“Bypass VST” bypasses only external VSTs. Noise reduction and voice shaping continue. You can turn bypass off at any time, but you cannot turn it on while audio is stopped, controls are locked, or no VST is on. If no VST is left on while audio runs, bypass ends.

Press “Lock controls” to stop device and VST setup changes; “Locked” then appears below the button. While locked, Stop and “Emergency mute” stay available. Press it again to unlock. You cannot lock while audio is stopped.

## Listening to music {#for-music}

### Current status (see whether sound is playing) {#music-stage}

Read the top band the same way as for streaming and calls. The audio path shows the playback source and output names joined by an arrow. While audio is stopped, the button says “Start audio”. While audio is running, it says “Stop”. The band omits the elapsed timer and Voice Check button, and “Voice path” does not appear. The left rail is “Home”, “Effects” and “Settings”. Ctrl+1–3 open those pages in the same order.

At the top of Home is the “Sound flow” stage. Normal status and path stay in the top band; the stage header shows only alerts such as “Comparing with original”, “Silent”, or “No playback source or output chosen yet”. The icon buttons on the right are “Connection settings” (opens “Connection” under “Settings”) and “Visuals” (toggles the aurora on the spot). The same toggle is also in “Aurora and waveform visuals” under “General” in “Settings”.

While audio is stopped, and until the first values arrive after start, the stage shows only a calm aurora horizon. When sound is arriving, translucent aurora curtains overlap and move with the relative dynamics of the music, so even loudly mastered tracks still move expressively. After pause, stop, or mute, the curtains fade over about 1.8 seconds. When animation effects are off in Windows, the curtains do not scroll and show only the current level. If you turn “Visuals” off, or turn off “Aurora and waveform visuals” in “General” under “Settings”, the aurora canvas folds away to a single header row. Every control still works.

The middle of Home has two columns: “Presets” on the left, and the “VST” card on the right. In a narrow window they stack in one column. When you use the broadcast mix, the right column also shows “Broadcast mix” and “Finish broadcast audio with VST”.

After a few seconds of silence, a hint appears under the stage. If Auralyn recognizes the virtual cable pair, the hint names the output to select in your player. The hint stays hidden while sound is arriving, while processing is stopped, or when you capture application audio directly.

### Playback source and output meters (check the level) {#music-meters}

“Playback source” in the column on the right of the screen is the bar for incoming sound. The number on “Output” is the output peak held for a while, labeled “Peak”.

The bar's scale and colors, what appears while stopped, and “A bit low”, “In range” and “Too loud” next to “Output” are the same as [for streaming and calls](#meters).

### Sound flow {#music-flow}

The music stage shows aurora curtains that move with the relative dynamics of the music instead of the voice “Before” and “After” waveform and legend. Do not use it to read your listening level. When visuals are off, the aurora is not shown.

### Shape the sound (process with a VST) {#music-sound}

Read the “VST” card the same way as [for streaming and calls](#sound). The noise reduction and voice shaping guidance for streaming and calls is not shown. To add or reorder VSTs, open “VST” under “Effects” with “Open Effects”.

“Presets” shows preset buttons that switch in one click (the active button is highlighted with a check), “Restore previous”, and “Save & manage”. The card appears even when there are no presets yet. In that case, save the current sound from “Save & manage”. “Save & manage” opens “Presets” under “Effects”, where you can save, rename, duplicate and delete presets. For listening to music, “Effects” lets you switch directly between “VST”, “Reduce loud peaks” and “Presets” from the “Sound path” bar at the top. Music and voice keep separate presets, and switching uses does not mix them.

### Check the connection (see whether it is connected) {#music-audio-check}

Home for listening to music does not show “Check the connection”. Check the audio path on the top band, and the incoming sound on “Playback source” in the right column. To change devices, open “Connection” under “Settings”.

### Controls on the right of the screen (stop or compare the sound) {#music-output}

From the top, the column on the right of the screen shows “Emergency mute”, “Playback source” with “Source volume” (folded while at 100%; press to open), “Output” with “Output volume”, and “Bypass VST”. “Lock controls” for streaming and calls is not shown for listening to music.

You can turn bypass off at any time, but you cannot turn it on while audio is stopped.

“Bypass VST” bypasses only VSTs. While comparing, the note reads “VST bypassed (peak protection unchanged)”.

## Related pages {#related}

- [Adjusting sound](./sound.md#noise-reduction)
- [Hotkeys](./shortcuts.md#actions)
- [Troubleshooting](./troubleshooting.md#no-sound)
