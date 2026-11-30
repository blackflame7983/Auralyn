---
title: "Adjusting sound"
description: "Make small changes and check them by recording and listening."
order: 6
uiLabels: ["Settings", "Sound", "Basics", "Noise reduction", "Shape voice", "Bypass VST", "Voice Check", "Open VST", "Add", "Add VST", "Folders to search", "Find VSTs", "Rescan all", "Standard", "Warm", "Bright", "Presets", "Switch VSTs too", "Save", "Switch", "Restore the previous state", "Import from file", "Create a preset", "Lock controls"]
---

## Noise reduction {#noise-reduction}

1. Open “Settings”, then “Sound”, then “Basics”, and check “Noise reduction”.
2. Adjust with fan or air-conditioning noise present. Nearby speech and music are not fully removed.
3. [Listen in Voice Check](./sound.md#voice-check) for missing speech.

## Voice shaping {#voice-shaping}

1. Adjust “Shape voice” in “Sound”. The type names are “Standard”, “Warm”, and “Bright”. “Warm” keeps more low end and does not change voice pitch. On Home, when the type choices are visible, they show the type. When the window is too short for them, an enabled card shows ON before the type name. Off stays OFF. You can choose the strength, type, and amount while it stays off. While it is off, these controls look muted, and the sound does not change until you turn it on.
2. Check changes to bass, volume differences and tone one at a time.
3. Record and listen after each small change. If the voice becomes thin or sharp, reduce the adjustment and compare.

## VST {#vst}

1. Open the VST page from the rail, or from “Open VST” or “Add” on Home, and choose an effect to add. When none are loaded, the home control is “Add”.
2. In “Add VST”, open “Folders to search” to include places other than the standard folders. The two standard folders cannot be removed. Only VST3 plugins are supported. Added folders remain the next time you open the app. A folder that cannot be found is listed without stopping the scan.
3. Adjust values in each VST's editor.
4. Use “Bypass VST” to listen with and without external VST effects.

While the saved chain is protected, current VST changes are not saved automatically. Read the notice on screen.

## Installing a VST {#vst-install}

1. Install a VST3 plugin using the steps from its distributor.
2. Many plugins install into the standard folders. “Add VST” searches those folders and any place you add in “Folders to search”.
3. After installing, open “Add VST”. Press “Find VSTs” when nothing is registered yet, or “Rescan all” when plugins are already listed.

## Presets {#modes}

A preset saves the VST chain, noise reduction and voice shaping together under a name, so you can switch them per song or scene. You can keep up to 10 presets, with names of up to 16 characters.

1. In “Sound”, open “Presets”, type a name and press “Save”. The current sound is saved as it is. To save without VSTs, clear “Switch VSTs too”.
2. Switch with “Switch” on a row, or pick from the chip on the top band. When there are no presets yet, the chip says “Create a preset”. [Hotkeys](./shortcuts.md#actions) and [OBS scene routing](./settings.md#obs) can switch presets too.
3. Switching to a preset with VSTs while audio runs is silent while the VSTs swap. Check before going live. The microphone, volume and mute do not change.

The buttons at the end of each row overwrite the preset with the current settings, rename it, move it, export it to a file, or delete it. Renaming or deleting a preset also moves or removes its hotkey and scene assignments. Bring an exported file back with “Import from file”. “Restore the previous state” goes back to the state before the last switch.

While “Lock controls” is on, presets with VSTs cannot be switched. Presets without VSTs still switch.

Sing and Talk saved in an earlier version become presets named 歌 and 雑談 the first time the app starts. Their hotkeys and OBS scene assignments move to those presets.

## Voice Check {#voice-check}

1. Open “Voice Check” from the top band and check recording readiness.
2. Record your voice and compare before and after processing.
3. Check the full stream sound with an [OBS recording](./obs.md#verify) too.

Recording captures voice before output volume and global mute. Treat numerical assessments as references and judge by listening.

## Related pages {#related}

- [Glossary](./glossary.md#terms)
- [Home overview](./home.md#stage)
- [Send audio to OBS](./obs.md#verify)
