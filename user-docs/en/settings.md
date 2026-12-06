---
title: "Settings reference"
description: "Find the right page and understand when to change it."
order: 8
uiLabels: ["Settings", "Connection", "Connection and dropout settings", "Sound", "Basics", "Singing tuning", "Loudness protection", "Reduce loud peaks", "Scope of protection, and how long the setting lasts", "Limit the broadcast peak level", "Detailed settings", "Current effect", "Lock controls", "OBS", "Connect to OBS", "Open OBS guide", "Not connected", "Connected", "Appearance", "Gaming", "Hotkeys", "System", "Use", "Switch", "Align", "Open Connection", "Audio will briefly cut out", "No connection changes", "Noise reduction", "Shape voice", "Presets", "Voice Check", "Scene routing", "No routing", "Preset with the same name", "Choose per scene", "Choose preset"]
---

## Connection {#audio}

In “Connection” on the left rail, choose microphone, output, connection method, sample rate and dropout settings. Split listening and broadcast outputs, whether to show stream mixing on Home, saved connections, singing and monitoring settings are also here.

“Use” at the top of the page switches between streaming or calls and listening to music with “Switch”. The confirmation window shows the home layout, whether voice processing stays on, and the devices, then saves them together. While audio is running it says “Audio will briefly cut out”. While audio is stopped it only saves. Each use remembers its last devices. If your last Music listening setup used app audio, switching does not change the sound; pick the app again on the Connection page and save. If switching fails, Auralyn goes back to the previous connection. The first time you choose a use, setup asks for the devices. If the home layout and the input purpose already differ, “Align” drafts the input purpose to match the layout. “Appearance” explains that the switch is under “Use” on the Connection page, and keeps “Open Connection”.

1. Check the devices and route you will change.
2. Open “Connection and dropout settings” to adjust the connection or dropouts.
3. When something has changed, review the changes before saving. “Audio will briefly cut out” appears only while audio is running and the connection has changed. When nothing has changed, only “No connection changes” is shown.

The button at the bottom saves connection settings. Saving a change while audio is running restarts audio. While audio is stopped, it starts audio.
Input/output presets save the connection settings you are editing. Loading a preset does not apply it to audio; review it and apply it using the button at the bottom. To save your voice and VST settings together, use “Presets” in “Sound”.
Split-output routing is saved and applied independently in its own section. Discarding edits there only restores that section's unapplied values.

## Sound {#sound}

“Sound” is split into “Noise reduction”, “Shape voice”, “Reduce loud peaks”, “Presets”, and “Voice Check”. Make small changes following [Adjusting sound](./sound.md#noise-reduction).

Noise reduction and voice adjustments in “Basics” apply as soon as you change the items that are on. These are the same values as the cards on Home. You can choose the strength, type, and amount while it stays off. The sound does not change until you turn it on. This note appears once, at the top of “Basics”. “Singing tuning” stays a draft until you preview it and apply it with the button at the bottom of the page.
In “Loudness protection”, turn “Reduce loud peaks” and “Limit the broadcast peak level” on or off with the switch beside each heading. They ease sudden loud sound. Upper limit and release are under “Detailed settings” and do not take effect until you apply them there. Leaving for another page or section while those values are unapplied asks you to confirm. Adjustments already applied stay in place when you leave. While listening to music, “Limit the broadcast peak level” stays hidden while off. It appears only while on, and you can turn it off with the switch. While “Lock controls” is on, the switches, numbers, and apply control cannot be changed. Unlock to change them. The status line does not repeat on or off. It appears only when the status cannot be read, a change is still being applied, or the audio is stopped. The upper limit and release time are always shown. While audio is running and “Limit the broadcast peak level” is on and acting on a split broadcast output, how much it is reducing right now appears under “Current effect” on the same page. At other times (audio stopped, the limit off, or no split output), it appears on the “Limit the broadcast peak level” card when its status can be read. While listening to music, “Reduce loud peaks” explains that it limits the sound that reaches your ears. The section you can open is “Scope of protection, and how long the setting lasts”.

## OBS {#obs}

Use “Settings” → “OBS”. The first heading, “Connect to OBS”, is where you set the endpoint and credentials. Next to the heading, the current connection state (such as “Not connected” or “Connected”) is shown. If this is your first time, “Open OBS guide” beside it walks you through preparing OBS. A connection does not confirm audio reception. [Check in OBS](./obs.md#verify).

“Scene routing” decides which [preset](./sound.md#modes) to switch to when the OBS scene changes. Pick one of “No routing”, “Preset with the same name” and “Choose per scene”. “Preset with the same name” switches only when a preset has the same name as the scene. “Choose per scene” lets you type an OBS scene name on each row and pick the preset with “Choose preset”. Scenes without an assignment do not switch.

Save scene routing in its own section. Once enabled and saved, routing responds to the next actual scene change. Connecting or reconnecting alone does not switch settings.

## Appearance {#appearance}

Choose a theme in “Settings” → “Appearance”. “Gaming” uses cut corners and italic headings. It glows only while a primary button is pressed, and while emergency mute is on.

Buttons sink slightly only while pressed. A switch thumb, and the mark when choosing one of several options, slide into place. Whether a save worked is shown by the result on screen. Incoming sound stays on the meters and the sound-flow band at the current level. The value is not delayed to look smoother. Turning off animation effects in Windows stops the sink and the slide, and leaves the color change. The motion is the same in every theme.

Display changes take effect immediately without changing audio connections or mute.

## Hotkeys {#shortcuts}

Assign keys in “Settings” → “Hotkeys”. Keys are saved and work as soon as you press them. Also review the [actions and precautions](./shortcuts.md#actions).

## System {#system}

“Settings” → “System” contains autostart, updates, audio processing settings, the control that opens diagnostics, and settings migration. Read warnings before changing settings. They do not guarantee better speed or stability.

After registration, advanced processing settings apply on the audio processing restart. They are held in the current app session and are not retained after the app exits.

## Related pages {#related}

- [Adjusting sound](./sound.md#noise-reduction)
- [Hotkeys](./shortcuts.md#assign)
- [Troubleshooting](./troubleshooting.md#dropouts)
