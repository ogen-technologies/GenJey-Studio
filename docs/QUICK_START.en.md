# GenJey Studio

[Français](../README.md) · [Build guide](../BUILDING.md) · [License](../LICENSE) · [Contributing](../CONTRIBUTING.md)

GenJey Studio is a free, local multitrack audio and MIDI workstation for Ubuntu 26.04 amd64. The main interface is in French. Stable release 1.0.0 includes non-destructive audio editing, a piano roll, internal instruments and effects, recording, automation, routing, scenes and WAV export. External plug-in hosting and full hardware qualification are pending.

## Run the Ubuntu package

On **Ubuntu 26.04 LTS for amd64** (64-bit Intel or AMD), open [GitHub Releases](https://github.com/ogen-technologies/GenJey-Studio/releases) and expand **Assets** for **1.0.0**. Save `genjey-studio_1.0.0_amd64.deb` and `genjey-studio-1.0.0.sha256` in the same folder. The source archive is optional.

Open a terminal in that folder and run both lines together. The check skips the source archive if absent. APT installs the application, launcher, icon and dependencies.

```sh
sha256sum --check --ignore-missing genjey-studio-1.0.0.sha256 &&
  sudo apt install ./genjey-studio_1.0.0_amd64.deb
```

### Launch and pin to the dock

Press **Super**, search for **GenJey Studio** and click the icon. To keep it on the dock, right-click the icon and choose **Pin to Dash** or **Add to Favorites**. Remove any development shortcut you previously pinned.

Running `genjey-studio` starts the same session. The launcher opens an existing project in `~/studio-project` first. Otherwise, it uses `GenJey Studio/Session` in your Music folder or your home directory. Press **Ctrl+O** to open another project. Run `genjey-studio --version` to check the installed version. The legacy `studio` command remains available.

### Optional desktop shortcut

If your desktop displays icons, run these lines **without sudo**. They locate the desktop folder in your system language.

```sh
desktop=$(xdg-user-dir DESKTOP) &&
  [ -d "$desktop" ] && [ ! "$desktop" -ef "$HOME" ] &&
  install -m 755 -t "$desktop" /usr/share/applications/io.github.ogensec.genjeystudio.desktop
```

Right-click the new desktop icon and select **Allow Launching**. If desktop icons are disabled, you can still launch the app from the applications menu or dock.

### Uninstall

Close the app and run `sudo apt remove genjey-studio`. Your projects, audio and preferences stay in place. Remove the desktop shortcut manually if you created one.

## Build from source

For the distributed source archive, install the [Ubuntu SDK and Rust 1.99.0](../BUILDING.md#environnement-ubuntu-2604-amd64), extract the archive and run the following commands at the workspace root. The release includes the locked Rust dependencies. For a Git checkout, first run `cargo fetch --locked`.

```sh
cargo build --offline --locked --release -p studio-desktop -p studio-render
./target/release/studio-desktop "$HOME/MyFirstMix"
```

## Audio and projects

For playback, use a running JACK server or PipeWire with JACK support. Set `STUDIO_NO_AUDIO=1` to edit and export without an audio device. Back up the entire project folder before opening an older session.

**Find a project** with **Ctrl+Shift+O**. Pin a saved folder to keep its path locally.
Close the project before moving it. The desktop app locks the project directory while editing.
The stable release reads schemas 1 to 15. Keep a backup before using older builds.
Space, Ping-pong, Chorus and Phaser require project format 13. Reverb 2
requires format 14 in both project files and recovery journals. The seven-band EQ requires format 15. Classic inserts retain their original sound until you convert them.

## Read the waveform and reach track effects

At a fixed zoom, changing selection leaves the waveform detail unchanged.
Use **×1** in the lower editor or **Affichage → Formes d’onde** to magnify
quiet passages, show the inner RMS envelope or separate the stereo channels.
This only changes the display. Manual zoom keeps the same time per pixel
across clips. **Tout** resets the view to the entire clip.

Click **+ FX** or **FX** on a track header or mixer strip for four insert slots.
Use the main knob, the bypass buttons or **⋮** to reorder and remove inserts.
Click the insert name for its full editor. During playback, **Écoute en direct**
confirms the audio engine is previewing your gesture. Press **Esc** to cancel.
Active automation takes precedence on the same parameter.

**Find a passage.** Select clips and click **Cadrer**. The arrows below the tracks step through up to 24 earlier views. Use the orange handles at the bottom of the waveform to adjust fades. Click **Noires** to switch from quarter notes to milliseconds.

**Check the mix.** In **F8**, click an insert name to edit it or **Crête** to jump to the highest peak. Press **F9**, then **Space** to monitor loudness, peak levels and stereo correlation. Hover over the spectrum to inspect a band. **Écouter en mono** affects listening only. Stopping playback or closing the monitor restores stereo.

## Make your first edit

1. **Ctrl+N** creates a project. **Ctrl+I** imports WAV, MP3 or FLAC audio. Two files go to two separate tracks.
2. Click the ruler and press **Space** to play. Press it again to stop and return to the start of this audition. The Pause button keeps the current position. Space controls the local player in the transition and export previews. Enter activates focused buttons. Select a clip and press **S** to split at the playhead. Right-click and choose **Couper ici** to split at the pointer.
3. Drag the middle of a clip to move it, the edges to trim it or a top corner to adjust a fade. **Ctrl+Z** undoes the last edit.
4. Click an insert name or press **F5** for the effects editor. Drag a knob vertically, hold **Shift** for fine adjustment or type a value. Compare **A/B**, choose a note division for delay or use **Tap**. **F6** adds an effects chain in one undoable step or saves your settings.
   - Click **+ Reverb 2** and open the insert. **Durée** sets decay from 0.2 to 20 seconds independently of room size. **Immense** sets a 20-second decay. **Couleur → Durée grave** adjusts the bass multiplier. For an older room, **Reverb 2 · 12 s** converts the same insert. **Retour dédié** moves it to its own bus.
   - **F8** opens or raises the independent **Pistes et effets** mixer. Drag the title bar to another display or resize with an edge. In this window **Ctrl+F** finds a track and **F4** toggles the inserts. Select an insert, then click the trash button **Retirer**. **Ctrl+Z** restores the effect, its settings and its position in the chain. Closing the mixer leaves the project open. **F1** opens searchable help in either window. Choose **Relier des pistes**, check multiple sources and click **Créer et relier** to process them through a shared bus. **Entrées…** changes its inputs. **F3** opens the compact mixer. **Ctrl+S** saves your work. The project limit is 128 tracks including groups and buses. Development builds with a 64-track limit cannot reopen larger projects.
   - In the project window, **Ctrl+F** focuses the library. Press **F4** to expand the arrangement or restore your panels. Drag a divider to resize a panel and double-click to reset it.
   - **EQ paramétrique** in **F5** or **F8** lets you click empty graph space to add up to seven points. Drag left or right for frequency, up or down for gain. Scroll for Q, hold **Shift** for precision and right-click for filter shapes. The blue overlay shows the insert input during playback. Gain automation stays on band 1.
   - In **Compresseur**, drag the threshold and ratio handles or click in the graph to probe a steady level. The main readout switches to measured gain reduction during playback. **Détecteur** selects an external sidechain. The one-click gain estimate uses the probe level and is capped at +6 dB.
5. Choose **Exporter** or press **Ctrl+E**. Select **Studio** for stereo 48 kHz / 24-bit PCM, **CD audio** for 44.1 kHz / 16-bit with TPDF dither, **Haute résolution** for 96 kHz / 24-bit or **Réf. d’écoute** for 32-bit float at the playback rate with the peak ceiling disabled. Rate conversion happens after mixing. For a cut or an echo, pause, place the playhead and choose **Écouter au curseur**. This loops up to eight seconds with the preceding effects history, before peak adjustment and encoding. Preview requires PipeWire. Keep **Résonance finale → Naturelle** to preserve the effect tail. A fixed tail of 0–60 seconds overrides the natural duration. Check the estimated size, choose a new filename and click **Exporter le WAV**. The optional −1 dBFS sample peak ceiling uses two passes and only attenuates the mix. For individual outputs choose **Pistes séparées** and a new folder.
6. For an automatically mastered stereo WAV, pause the arrangement and press **F7**. After analysis, click anywhere on the waveform and press **Space** to listen. Drag across a passage to loop it. Press **L** to leave the loop. Compare **A** (mix) and **B** (master) during playback without losing your place. Press **Space** again to stop and return to your cue. **Volume comparable** matches the levels for listening only. Choose a new filename and click **Exporter le master**. Track settings and the regular **Ctrl+E** export remain unchanged.

Copyright © 2026 Studio contributors. The program is distributed under the GNU GPL version 3 only, without warranty to the extent allowed by law. See [NOTICE](../NOTICE) for third-party terms and exceptions. Click the logo, then **Lire la licence GPL v3**, or run `studio --license`.
