---
title: "Settings reference"
description: "Find the right page and understand when to change it."
order: 8
uiLabels: ["Connection", "Input purpose", "Connection method", "Input source", "Output", "Quality and latency", "Separate monitor and broadcast outputs", "Voice (streaming, calls)", "Music listening", "Switch", "Start audio", "Apply changes", "No changes yet", "Unavailable while locked", "Application audio (WASAPI)", "Presets", "Sound", "Noise reduction", "Shape voice", "Reduce loud peaks", "Voice Check", "Reverb", "Sibilance (s sounds)", "Current effect", "Limit the broadcast peak level", "Detailed settings", "Lock controls", "Settings", "OBS", "Connect to OBS", "Not connected", "Connected", "Scene routing", "No routing", "Preset with the same name", "Choose per scene", "Choose preset", "Appearance", "Gaming", "Hotkeys", "System", "Windows integration", "Diagnostics", "Processing details", "Stream mix diagnostics", "Plugin management", "Refresh statistics", "Reset blocklist", "VSTs that couldn’t load", "Retry", "Switch to music listening", "Switch to streaming & calls", "Cancel", "This saves the current settings and stops audio. Check your devices and volume before starting again.", "Check your devices and volume before starting audio.", "Effects", "VST", "Aurora and waveform visuals", "Visuals", "Start audio on launch", "Starts only when your previous devices are ready (excluding app audio).", "General", "Connection map", "Guided", "Advanced settings", "Reduce dropouts", "Start with this setup", "Switch to this setup"]
---

## Connection {#audio}

For voice, use “Connection” on the left rail. For listening to music, use “Advanced settings” in “Connection” under “Settings”. Choose “Connection method”, “Input source”, the microphone (the playback source when listening to music) and “Output”. Voice also shows “Input purpose” first. Listening “Connection” does not show the non-editable “Input purpose” list. Sample rate and buffer size are inside the folded “Quality and latency” row, which shows the current values even while folded. With ASIO, you also choose the input channels and how the output is returned. For voice, to separate your own monitor from the broadcast output, use “Separate monitor and broadcast outputs” on the same page. For listening to music, switch between the tabs at the top of “Settings”: “General”, “Connection”, “Plugin management” and “System”. It opens on “General” first.

For listening to music, “Connection” starts with the “Connection map”, which shows the path of the sound and what to do next. Below it is either “Guided” or “Advanced settings”. In “Guided”, choose what you want to hear and where you listen, and Auralyn recommends a connection. It opens on “Advanced settings” if your saved connection uses ASIO, and on “Guided” otherwise. If you change a choice in “Guided” and then move to “Advanced settings”, your choices are filled in there. While audio is running, “Reduce dropouts” at the bottom lets you try a buffer one step larger without saving it.

For voice, “Input purpose” is “Voice (streaming, calls)” or “Music listening”. To change between music and voice, press “Switch to music listening” at the top of “Connection” for voice, or “Switch to streaming & calls” at the bottom of “System” under “Settings” for music. The confirmation says “This saves the current settings and stops audio. Check your devices and volume before starting again.” Press the same button to continue, or “Cancel” to stay. After the switch, Auralyn shows “Check your devices and volume before starting audio.” and audio stays stopped. Volume, loud-peak protection, the VST chain and presets are saved for each use, and a switch loads that use’s saved values. Switching does not unmute.

For voice, if you have started audio before with the other purpose, that connection is shown, and “Switch” puts it into your selection. That “Switch” alone does not change the use. If you choose the other purpose and start, the same confirmation appears.

When you have chosen, press “Start audio” (“Start with this setup” when listening to music) while audio is stopped, or “Apply changes” (“Switch to this setup” when listening to music) while it is running. Audio also stays stopped right after launch unless “Start audio on launch” is on for listening to music. While running, Auralyn stops the audio and starts again with the chosen devices, so the sound cuts out briefly. When your choice is the same as the current one, “No changes yet” appears and the button cannot be pressed. While controls are locked, it says “Unavailable while locked”.

Choosing “Application audio (WASAPI)” as the input source captures sound from a playing application. It is available only when the connection method is WASAPI.

To save your voice and VST settings together, use “Presets” in “Sound” for voice, or “Presets” in “Effects” for listening to music.

## Sound {#sound}

For voice, “Sound” is split into “Noise reduction”, “Shape voice”, “Reduce loud peaks”, “Presets”, and “Voice Check”. For listening to music, “Effects” is split into “VST”, “Presets” and “Reduce loud peaks”. Make small changes following [Adjusting sound](./sound.md#noise-reduction).

In “Noise reduction” and “Shape voice”, items that are on apply as soon as you change them. You can choose the settings while it stays off. The sound does not change until you turn it on. This note appears once, at the top of each page. The “Shape voice” page also has the “Reverb” and “Sibilance (s sounds)” cards. Next to the controls, “Current effect” shows how much each stage is lowering the level right now.

The “Reduce loud peaks” page has two cards: “Reduce loud peaks” and “Limit the broadcast peak level”. They ease sudden loud sound. Turn each on or off with the switch beside its heading. Upper limit and release are under “Detailed settings”. While “Lock controls” is on, the switches and numbers cannot be changed. Unlock to change them. When the status cannot be read, a change is still being applied, or the audio is stopped, the card says so. The app restores each switch, upper limit and release time separately for music and voice. For listening to music, “Reduce loud peaks” describes limiting sudden loud peaks after output volume, and does not mention a broadcast output.

“Limit the broadcast peak level” acts only on the broadcast output when you separate the monitor and broadcast outputs. While audio is running and the limit is on and acting on a split broadcast output, how much it is reducing right now appears under “Current effect” on the same page. At other times (audio stopped, the limit off, or no split output), it appears on the “Limit the broadcast peak level” card when its status can be read.

## OBS {#obs}

“OBS” appears only in Voice “Settings”. Use “Settings” → “OBS”. The first heading, “Connect to OBS”, is where you set the endpoint and credentials. Next to the heading, the current connection state (such as “Not connected” or “Connected”) is shown. To prepare OBS, see [Send audio to OBS](./obs.md#connect). A connection does not confirm audio reception. [Check in OBS](./obs.md#verify). Listening “Settings” does not include “OBS”. Open “System” under “Settings”, press “Switch to streaming & calls”, then set it up after you return to voice.

“Scene routing” decides which [preset](./sound.md#modes) to switch to when the OBS scene changes. Pick one of “No routing”, “Preset with the same name” and “Choose per scene”. “Preset with the same name” switches only when a preset has the same name as the scene. “Choose per scene” lets you type an OBS scene name on each row and pick the preset with “Choose preset”. Scenes without an assignment do not switch.

Save scene routing in its own section. Once enabled and saved, routing responds to the next actual scene change. Connecting or reconnecting alone does not switch settings.

## Appearance {#appearance}

For voice, choose a theme in “Settings” → “Appearance”. For listening to music, use “Appearance” in “Settings” → “General”. “Gaming” uses cut corners and italic headings. It glows only while a primary button is pressed, and while emergency mute is on. For listening to music, “General” also has “Aurora and waveform visuals”. The “Visuals” button on the Home stage also turns them on or off on the spot. Every control still works with visuals off.

Buttons sink slightly only while pressed. A switch thumb, and the mark when choosing one of several options, slide into place. Whether a save worked is shown by the result on screen. Incoming sound stays on the meters and the sound-flow band at the current level. The value is not delayed to look smoother. Turning off animation effects in Windows stops the sink and the slide, and leaves the color change. The motion is the same in every theme.

Display changes take effect immediately without changing audio connections or mute.

## Hotkeys {#shortcuts}

“Hotkeys” appears only in Voice “Settings”. Assign keys in “Settings” → “Hotkeys”. Keys are saved and work as soon as you press them. Also review the [actions and precautions](./shortcuts.md#actions). Listening “Settings” does not include “Hotkeys”. Open “System” under “Settings”, press “Switch to streaming & calls”, then assign keys after you return to voice.

## System {#system}

For voice, “Settings” → “System” contains “Windows integration” (the notification area icon), “Diagnostics” (folded by default; opens when dropouts warn, or when you come from “Processing details” in the right column), “Stream mix diagnostics” and “Plugin management”. For listening to music, “System” contains “Diagnostics” (also folded by default) and the list of keys in the app, with “Switch to streaming & calls” and the app version at the bottom. When the broadcast mix is in use, “Stream mix diagnostics” also appears. For listening to music, “Windows integration” and “Start audio on launch” are in “General”. “Start audio on launch” is off by default, with the ⓘ hint reading “Starts only when your previous devices are ready (excluding app audio).” When it is on, Auralyn starts audio only in music listening, and only when the previous devices are ready, with no cable loop or recovery issue, keeping the previous volume and mute. Streaming and calls never start audio on launch. In “Diagnostics”, check how many processing delays and dropouts happened, and use “Refresh statistics” to read them again. For voice, “Plugin management” is under “System” and holds “Reset blocklist”. For listening to music, “Plugin management” is a tab in “Settings”, where you also add [places to search for VSTs](./sound.md#vst). “Reset blocklist” clears the record of plugins that could not be read, so the next scan checks those files again. To check one file again, press “Retry” on that row under “VSTs that couldn’t load”.

## Related pages {#related}

- [Adjusting sound](./sound.md#noise-reduction)
- [Hotkeys](./shortcuts.md#assign)
- [Troubleshooting](./troubleshooting.md#dropouts)
