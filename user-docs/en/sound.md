---
title: "Adjusting sound"
description: "Make small changes and check them by recording and listening."
order: 6
uiLabels: ["Sound", "Noise reduction", "Shape voice", "Standard", "Warm", "Bright", "VST", "Open VST page", "Add VST", "Folders to search", "Bypass VST", "Rescan", "Presets", "Save", "Switch VSTs too", "Switch", "Create a preset", "Import from file", "Restore the previous state", "Lock controls", "Voice Check", "Switch to music listening", "Switch to streaming & calls", "Add to favorites", "Remove from favorites", "Details", "Vendor", "Version", "Category", "Location", "Class ID", "Unknown", "Learn more", "VSTs that couldn’t load", "Retry", "Effects", "Open Effects", "Settings", "Plugin management", "Choose folder…", "Add folder", "Add in Effects", "Reduce loud peaks"]
---

## Noise reduction {#noise-reduction}

1. Open “Sound” on the left, then “Noise reduction”.
2. Adjust with fan or air-conditioning noise present. Nearby speech and music are not fully removed.
3. [Listen in Voice Check](./sound.md#voice-check) for missing speech.

## Voice shaping {#voice-shaping}

1. Adjust “Shape voice” in “Sound”. The type names are “Standard”, “Warm”, and “Bright”. “Warm” keeps more low end and does not change voice pitch. You can choose the strength, type, and amount while it stays off. While it is off, these controls look muted, and the sound does not change until you turn it on.
2. Check changes to bass, volume differences and tone one at a time.
3. Record and listen after each small change. If the voice becomes thin or sharp, reduce the adjustment and compare.

## VST {#vst}

1. For voice, open the VST page from “VST” on the rail, or from “Open VST page” on the “VST” card on Home. For listening to music, open “VST” under “Effects” on the rail, or use “Open Effects” on Home. Choose a VST in the box at the top and press “Add VST”. Favorites come first, then recently added VSTs (up to 8). Starred VSTs show ★ in the list. To favorite a VST, add it to the rack first, listen, then use ★ / ☆ on the rack row for “Add to favorites” or “Remove from favorites”. You can keep up to 64 favorites.
2. Open “Details” for the chosen VST to see “Vendor”, “Version”, “Category”, “Location” and, when present, “Class ID”. A missing value shows “Unknown”.
3. For voice, use “Folders to search” on the VST page to include places other than the standard folders. For listening to music, press “Folders to search” on the “VST” screen to open “Plugin management” under “Settings”. Pick a folder with “Choose folder…”, or type its path and press “Add folder”; Auralyn adds it and searches again. When the search finds at least one VST, it shows how many were found, and “Add in Effects” takes you back to the “VST” screen. When it finds none, it shows what to do next. The two standard folders cannot be removed. Only VST3 plugins are supported. Added folders remain the next time you open the app. A folder that cannot be found is listed without stopping the scan.
4. Adjust values in each VST's editor. For a loaded VST, open “Learn more” on the row to see the file location. A VST that cannot be loaded shows the location under the row.
5. Use “Bypass VST” to listen with and without external VST effects.

VSTs that failed during the scan appear under “VSTs that couldn’t load” on the right for voice, or in “Plugin management” under “Settings” for listening to music (with a notice on the music “VST” screen, where “Folders to search” opens it), showing the reason and location. After you fix the cause, press “Retry” on that row to check that file again. Retry is unavailable while a scan is running.

While the saved chain is protected, current VST changes are not saved automatically. Read the notice on screen.

## Installing a VST {#vst-install}

1. Install a VST3 plugin using the steps from its distributor.
2. Many plugins install into the standard folders. The voice VST page, and “VST” under “Effects” for listening to music, search those folders and any place you add in “Folders to search”.
3. After installing, press “Rescan”. Choose a VST it finds in the box at the top and add it with “Add VST”.

## Presets {#modes}

Music presets save your VST chain and plug-in settings. Voice presets also save noise reduction and voice shaping. You can keep up to 10 presets, with names of up to 16 characters. Music and voice keep separate presets. “Switch to music listening” or “Switch to streaming & calls” loads the presets for that use.

1. For voice, open “Presets” in “Sound”. For listening to music, open “Presets” in “Effects”. Type a name and press “Save”. The current sound is saved as it is. To save a voice preset without VSTs, clear “Switch VSTs too”.
2. Switch with “Switch” on a row, or pick from the chip on the top band. When there are no presets yet, the chip says “Create a preset”. For voice, [hotkeys](./shortcuts.md#actions) and [OBS scene routing](./settings.md#obs) can switch presets too.
3. Switching to a preset with VSTs while audio runs is silent while the VSTs swap. Check before going live. The microphone, volume and mute do not change.

From the buttons at the end of each row (or the menu at the right end of each row for listening to music), you can overwrite the preset with the current settings, rename it, duplicate it, move it, export it to a file, or delete it. Duplicate makes another preset with the same contents. You cannot duplicate when you already have 10 presets. Renaming or deleting a voice preset also moves or removes its hotkey and scene assignments. Bring an exported file back with “Import from file”. “Restore the previous state” goes back to the state before the last switch. Home for listening to music can also switch presets and restore the previous state. For listening to music, “Effects” also has “Reduce loud peaks”.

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
