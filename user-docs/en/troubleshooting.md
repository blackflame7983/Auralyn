---
title: "Troubleshooting"
description: "Find checks and a next action for each symptom."
order: 7
uiLabels: ["Emergency mute", "Output volume", "Running", "Unmute", "At 0%: reset to 100%", "Output", "Microphone", "Playback source", "Connection", "Check the connection", "Check at the destination", "Destination input or source name", "Diagnostics", "Settings", "System", "Plugin management", "Buffer size", "Quality and latency", "Apply changes", "Bypass VST", "VST", "Rescan", "Folders to search", "Not loaded", "Reload not-loaded VSTs", "Stop", "Stop Auralyn’s audio", "Quit Auralyn", "Start audio", "Switch to music listening", "Switch to streaming & calls", "Start audio on launch", "Couldn’t open settings", "Retry", "Back up broken files and continue", "Some plug-ins could not load. Retry or remove them on the VST page.", "Some plug-ins could not load. Retry or remove them on the Effects page.", "Open VST page", "Start without missing plug-ins", "VSTs that couldn’t load", "Turn off this VST", "Audio was interrupted. Check your device connection, then resume.", "Resume", "Effects", "Open Effects", "Reduce dropouts", "Try without saving", "Advanced settings"]
---

## Settings will not open {#settings-open}

1. Check first: see whether the launch screen says “Couldn’t open settings”.
2. One action in Auralyn: press “Retry”. If settings still will not open, press “Back up broken files and continue”. Broken saved files are kept, with `.bad` added to the name. If the volume file was backed up, Auralyn opens muted for safety.
3. If it persists: leave the `.bad` files in place, check your devices and volume, then press “Start audio”.

## No sound {#no-sound}

1. Check “Emergency mute” and “Output volume”. Keep your headphones or speakers at a low volume.
2. Check that the top band says “Running”. Right after launch (except when “Start audio on launch” is on for listening to music and the previous devices are ready), and after “Switch to music listening” or “Switch to streaming & calls”, audio stays stopped, so press “Start audio”. Press “Unmute” if it appears next to “Output”. Switching uses does not unmute. If you see “At 0%: reset to 100%”, raise the volume gradually or press the button if you want full volume.
3. For music, play a track and watch “Playback source”. If the bar stays still, check [your player's output](./setup.md#first-steps-music). If it moves but you hear nothing, check the listening device in “Connection” under “Settings”. If you hear both versions, stop playback and check whether another route also plays the original audio.
4. For voice, if the “Microphone” bar stays still, choose your microphone again in “Connection” on the left and check microphone permission and mute in Windows. For a virtual cable output, check your [local listening route](./obs.md#monitor) too.

## Others cannot hear you {#not-received}

1. Check first: the receiving app's input must connect to Auralyn's output device.
2. One action in Auralyn: choose your use in “Check the connection” on Home, then open how to check the receiving side with “Check at the destination”. You can note the input or source name selected in the receiving app in “Destination input or source name”.
3. If it persists: follow the [OBS](./obs.md#connect) or [call](./discord.md#connect) steps to check receiving-app mute and meters, then listen.

## Sound cuts out {#dropouts}

1. Check first: check how many processing delays and dropouts happened in “Diagnostics” under “Settings” → “System”.
2. One action in Auralyn: for voice, increase “Buffer size” under “Quality and latency” in “Connection” on the left, then press “Apply changes”. For listening to music, keep audio running, open “Reduce dropouts” in “Connection” under “Settings”, then press “Try without saving” and compare. This may improve stability but increases latency.
3. If it persists: compare with external VSTs bypassed using “Bypass VST”. For call-only dropouts, also compare [receiving-app processing](./discord.md#processing).

## Audio is delayed {#latency}

1. Check first: whether monitoring passes through OBS or Windows.
2. One action in Auralyn: try a smaller “Buffer size” under “Quality and latency” in “Connection” on the left for voice, or in “Advanced settings” in “Connection” under “Settings” for listening to music. Revert if dropouts increase.
3. If it persists: compare external VSTs and monitoring routes one at a time. OBS sync offset cannot speed up your own monitor.

## VST will not load {#vst-load}

1. Check first: read the loading error and confirm the VST is installed. If audio cannot start, Auralyn shows “Some plug-ins could not load. Retry or remove them on the VST page.” (“Some plug-ins could not load. Retry or remove them on the Effects page.” when listening to music).
2. One action in Auralyn: for voice, open “VST” on the left; for listening to music, open “Plugin management” under “Settings”. Then press “Rescan” to search the folders again. If a VST3 plugin is outside the standard folders, add that folder in “Folders to search” on the same page; Auralyn searches again right away. A folder that cannot be found stays in the list with the reason. A VST in the chain that cannot be loaded shows “Not loaded”; reload it with “Reload not-loaded VSTs”. VSTs that failed during the scan appear under “VSTs that couldn’t load” on the same page; press “Retry” on that row to check that file again. To start while missing VSTs stay in the saved rack, check them with “Open VST page” (“Open Effects” when listening to music), then press “Start without missing plug-ins”. The saved rack stays as it is, and the skipped VSTs remain in their slots.
3. If it persists: review the original error detail and the VST installation location. While the saved chain is protected, current changes are not saved automatically.

## VST editor will not open {#vst-editor}

1. Check first: read the notice that the editor could not be opened, and that the saved rack is unchanged.
2. One action in Auralyn: press “Turn off this VST” or “Open VST page” (“Open Effects” when listening to music). Turning the VST off does not remove it from the saved rack.
3. If it persists: for voice, check that slot on “VST” on the left; for listening to music, check it on “VST” under “Effects”, and delete and add it again if needed.

## Audio stopped unexpectedly {#stream-error}

1. Check first: see whether Auralyn shows “Audio was interrupted. Check your device connection, then resume.”
2. One action in Auralyn: check the device connection, then press “Resume”.
3. If it persists: choose the devices again in “Connection” on the left for voice, or in “Connection” under “Settings” for listening to music.

Use the OBS test tone only when it cannot reach streams, recordings or calls.

## Audio keeps running after you close the window {#still-running}

When the notification area icon is available, closing the window hides Auralyn in the tray, and the audio keeps running. To stop it, press “Stop” on the top band (hovering shows “Stop Auralyn’s audio”). To quit the app, choose “Quit Auralyn” from the notification area icon. To silence the sound while Auralyn keeps running, use “Emergency mute”.

## Related pages {#related}

- [First setup](./setup.md#purpose)
- [Settings reference](./settings.md#audio)
- [Glossary](./glossary.md#terms)
