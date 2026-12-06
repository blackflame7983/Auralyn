---
title: "Troubleshooting"
description: "Find checks and a next action for each symptom."
order: 7
uiLabels: ["Emergency mute", "Output volume", "Running", "Muted / 0%", "Output", "Microphone", "Connection", "Check the connection", "Check at the destination", "Destination input or source name", "Diagnostics", "Settings", "System", "Buffer size", "Quality and latency", "Apply changes", "Bypass VST", "VST", "Rescan", "Folders to search", "Not loaded", "Reload not-loaded VSTs", "Stop", "Stop Auralyn’s audio", "Quit"]
---

## No sound {#no-sound}

1. Check first: microphone connection, “Emergency mute” state and whether “Output volume” is zero.
2. One action in Auralyn: check that the status on the top band says “Running”. If “Muted / 0%” appears on “Output” in the column on the right of the screen, press it to bring the sound back. If the “Microphone” bar does not move, choose the microphone again in “Connection”.
3. If it persists: check Windows microphone permission, mute and other apps using the device. For a virtual cable output, check your [local listening route](./obs.md#monitor) too.

## Others cannot hear you {#not-received}

1. Check first: the receiving app's input must connect to Auralyn's output device.
2. One action in Auralyn: choose your use in “Check the connection” on Home, then open how to check the receiving side with “Check at the destination”. You can note the input or source name selected in the receiving app in “Destination input or source name”.
3. If it persists: follow the [OBS](./obs.md#connect) or [call](./discord.md#connect) steps to check receiving-app mute and meters, then listen.

## Sound cuts out {#dropouts}

1. Check first: check how many processing delays and dropouts happened in “Diagnostics” under “Settings” → “System”.
2. One action in Auralyn: increase “Buffer size” under “Quality and latency” in “Connection”, then press “Apply changes”. This may improve stability but increases latency.
3. If it persists: compare with external VSTs bypassed using “Bypass VST”. For call-only dropouts, also compare [receiving-app processing](./discord.md#processing).

## Audio is delayed {#latency}

1. Check first: whether monitoring passes through OBS or Windows.
2. One action in Auralyn: try a smaller “Buffer size” under “Quality and latency” in “Connection”. Revert if dropouts increase.
3. If it persists: compare external VSTs and monitoring routes one at a time. OBS sync offset cannot speed up your own monitor.

## VST will not load {#vst-load}

1. Check first: read the loading error and confirm the VST is installed.
2. One action in Auralyn: open “VST” on the left and press “Rescan” to search the folders again. If a VST3 plugin is outside the standard folders, add that folder in “Folders to search”, then press “Rescan”. A folder that cannot be found stays in the list with the reason. A VST in the chain that cannot be loaded shows “Not loaded”; reload it with “Reload not-loaded VSTs”.
3. If it persists: review the original error detail and the VST installation location. While the saved chain is protected, current changes are not saved automatically.

Use the OBS test tone only when it cannot reach streams, recordings or calls.

## Audio keeps running after you close the window {#still-running}

When the notification area icon is available, closing the window hides Auralyn in the tray, and the audio keeps running. To stop it, press “Stop” on the top band (hovering shows “Stop Auralyn’s audio”). To quit the app, choose “Quit” from the notification area icon. To silence the sound while Auralyn keeps running, use “Emergency mute”.

## Related pages {#related}

- [First setup](./setup.md#purpose)
- [Settings reference](./settings.md#audio)
- [Glossary](./glossary.md#terms)
