# GenJey Studio 1.0.0 pour Ubuntu

[Installation](#installation) · [Dock et bureau](#dock-et-bureau) · [Montage rapide](#montage-rapide) · [Production](#production) · [Dépannage](#dépannage) · [Désinstallation](#désinstallation)

## Installation

Le paquet cible **Ubuntu 26.04 LTS amd64** (Intel ou AMD 64 bits). Ouvrez les [versions GitHub](https://github.com/ogen-technologies/GenJey-Studio/releases). Dans **Assets** de la version **1.0.0**, enregistrez `genjey-studio_1.0.0_amd64.deb` et `genjey-studio-1.0.0.sha256` dans le même dossier.

Depuis un terminal ouvert dans ce dossier, lancez ces lignes ensemble. La vérification ignore l’archive source si elle est absente. APT installe le lanceur, l’icône, Qt et les dépendances audio.

```sh
sha256sum --check --ignore-missing genjey-studio-1.0.0.sha256 &&
  sudo apt install ./genjey-studio_1.0.0_amd64.deb
```

Le paquet fournit `genjey-studio`, son alias `studio` et l’outil `studio-render`. Il remplace l’ancien paquet de développement `studio`. Vérifiez la version avec `genjey-studio --version`.

## Dock et bureau

- **Lancer** — appuyez sur **Super**, recherchez **GenJey Studio** et ouvrez-le, ou tapez `genjey-studio` dans un terminal.
- **Épingler** — faites un clic droit sur l’icône puis choisissez **Épingler au Dash**, **Épingler au tableau de bord** ou **Ajouter aux favoris**. Si vous aviez épinglé une version de développement, retirez cet ancien favori.
- **Créer un raccourci sur le bureau** — si votre session affiche les icônes du bureau, exécutez ces lignes **sans sudo**. Le chemin du bureau suit la langue du système.

```sh
desktop=$(xdg-user-dir DESKTOP) &&
  [ -d "$desktop" ] && [ ! "$desktop" -ef "$HOME" ] &&
  install -m 755 -t "$desktop" /usr/share/applications/io.github.ogensec.genjeystudio.desktop
```

Faites un clic droit sur le raccourci et choisissez **Autoriser l’exécution** ou **Autoriser le lancement**. Vous pouvez aussi garder uniquement l’icône dans le dock.

## Retrouver ses projets

Le lanceur ouvre en priorité un projet existant dans `~/studio-project`. Sinon, il utilise `GenJey Studio/Session` dans le dossier Musique ou, à défaut, dans votre dossier personnel. **Ctrl+O** ouvre un projet et **Ctrl+Maj+O** affiche les favoris. Fermez un projet avant de le déplacer.

## Montage rapide

Cliquez sur le logo pour afficher la version de GenJey Studio. Espace démarre la lecture,
puis l’arrête en revenant au point de départ. Cliquez sur la règle pour repartir d’un autre
point. La touche Début arrête la lecture et revient à zéro.

Créez un projet avec Ctrl+N. Si le projet actuel a changé, vous pouvez choisir
« Créer sans sauvegarder » en conservant la dernière sauvegarde et le journal
de récupération, « Sauvegarder et créer » ou « Annuler ».

Sélectionnez ensemble deux WAV, MP3 ou FLAC avec
Ctrl+I. Chaque fichier rejoint une piste. Glissez depuis le centre pour déplacer,
depuis un bord pour rogner ou restaurer, depuis un coin supérieur pour régler
un fondu. Ctrl + glisser copie. Maj ignore la grille. Pour couper, cliquez sur
la règle puis appuyez sur S ou activez les ciseaux avec B. Échap annule le geste.
Un clic droit sur un clip audio propose « Couper ici » et « Couper au curseur ».
Pour supprimer une piste avec ses clips, faites un clic droit sur son nom à gauche
de l’arrangement puis choisissez « Supprimer la piste ». Ctrl+Z la restaure.
Les fichiers audio restent sur le disque.

Encadrez les clips en glissant depuis une zone vide. Ctrl+clic ajoute ou
retire un clip et Ctrl+A sélectionne tout l’arrangement. Glissez le groupe pour
le décaler en conservant les pistes. Alt+← et Alt+→ décalent d’un pas ou de
10 ms en mode libre. S coupe les clips audio traversés en une opération.
Ctrl+D répète le groupe à la suite. Suppr retire la sélection. Ctrl+C et
Ctrl+X préparent une copie ou une coupe, Ctrl+V colle sur les pistes d’origine.

Détail montre les échantillons de la source simple au début de la sélection
ou au curseur, y compris en lecture inversée. Maintenez Maj pour ignorer
la grille musicale. Une prise composite inversée conserve les restrictions
de coupe. Glissez sur l’onde pour garder, scinder ou retirer une plage. Ctrl+L
la lit en boucle sur une sortie active. Pour une transition, sélectionnez
le second clip, cliquez sur Enchaîner, choisissez le premier et réglez le
fondu en secondes. Zéro place les clips bout à bout.

**F3** affiche la console compacte sous l’arrangement. **F8** ouvre le mixeur
détaché. **Isoler + FX** donne au clip sa propre piste avec des réglages
indépendants. **F4** agrandit la zone de montage dans la fenêtre du projet.
F5 ouvre l’éditeur d’effets. Tournez un potentiomètre en glissant verticalement,
maintenez Maj pour un réglage fin ou saisissez la valeur. A et B comparent deux
réglages du même effet. F6 ouvre les chaînes d’effets et permet de les mémoriser.
F1 ouvre l’aide. Ctrl+Z annule une opération et Ctrl+Maj+Z la rétablit.

Ctrl+S sauvegarde le projet avec ses médias. Les fichiers d’origine restent intacts.
Les imports MP3 et FLAC créent un WAV dans le projet. Un montage réutilise ces fichiers.
Deux morceaux de trois minutes à 44,1 kHz stéréo occupent environ 121 Mio en
WAV de travail float32. Exporter indique le poids estimé du mix.
Les contrôles de capacité sur le volume de destination ne réservent pas de place.

Les vumètres affichent les crêtes des deux canaux. Cliquez pour réinitialiser
les témoins. Le bouton Normaliser vise −1 dBFS avant effets et fondus.

## Production

### Synchroniser deux titres

Sélectionnez le deuxième clip audio puis **Synchroniser**. Vérifiez le tempo et le premier temps de chaque titre. **Écouter la boucle** utilise la sortie PipeWire par défaut via `pw-play`. **Appliquer** aligne le morceau entrant et règle les fondus en une opération. **Bord → Étirer** change la durée de 80 à 125 % et permet d’accorder le clip de −12 à +12 demi-tons. **M** gère les repères dans l’arrangement.

### Mixer et écouter

**F8** ouvre **Pistes et effets** dans une fenêtre indépendante. Pour appliquer une même chaîne à plusieurs pistes, cliquez sur **Relier des pistes**, cochez les sources et choisissez **Créer et relier**. Modifiez la chaîne sur la tranche commune. **F9** ouvre le moniteur du master. L’écoute mono laisse les exports en stéréo.

Le piano, le séquenceur pas à pas et la liste affichent les mêmes notes. Vous pouvez programmer les instruments intégrés, importer des notes MIDI, relier des copies de clips et détacher une variante. Choisissez les ports ALSA pour enregistrer le MIDI. L’ouverture du projet laisse le micro désactivé.

Les onze traitements intégrés fonctionnent sur les pistes et les bus. Le gel de piste crée un WAV stéréo après les effets. **Réactiver** restitue la chaîne. En automation, **Touch** écrit pendant le geste, **Latch** tient la dernière valeur et **Write** remplace toute la plage parcourue. **Appliquer** valide la courbe en une seule opération annulable.

### Exporter

- **Ctrl+E** ouvre les profils **CD audio**, **Studio**, **Haute résolution** et **Réf. d’écoute**. Ce dernier conserve la fréquence du moteur en flottant 32 bits. Les autres profils convertissent le mix après les effets. Choisissez de 44,1 à 192 kHz, le PCM 16 ou 24 bits avec dither TPDF en option ou le flottant 32 bits.
- Pour vérifier un raccord, mettez en pause puis utilisez **Écouter au curseur**. Gardez **Résonance finale → Naturelle** pour inclure la fin des effets. Consultez le poids estimé et choisissez un nouveau nom.
- **F7** analyse le morceau et prépare un master automatique. Comparez **A** et **B** à volume comparable avant d’utiliser **Exporter le master**. Le mix original reste disponible avec **Ctrl+E**.
- **Pistes séparées** crée un WAV flottant 32 bits par sortie active vers le master, bus et retours compris. Le fichier `stems.json` donne la liste. Alignez-les au même départ à gain unitaire pour reconstituer le mix.
- **Préparer une copie autonome** rassemble les médias vérifiés dans un nouveau dossier. Le rendu inclut l’arrangement et les performances du lanceur déjà capturées.

### Ligne de commande

Remplacez les noms en majuscules par vos chemins. Choisissez des destinations libres.

```sh
studio-render automation-demo NOUVEAU_DOSSIER
genjey-studio NOUVEAU_DOSSIER
studio-render export PROJET NOUVEAU_MIX.wav 48000 --format pcm24 --dither tpdf
studio-render portable PROJET NOUVEAU_DOSSIER_AUTONOME
```

## Dépannage

| Situation | Vérification |
|---|---|
| APT ne trouve pas le paquet | Ouvrez un terminal dans le dossier du téléchargement. Gardez le préfixe `./` du fichier `.deb`. `dpkg --print-architecture` doit indiquer `amd64`. |
| Échec de la vérification SHA-256 | Téléchargez de nouveau le paquet et le fichier de sommes de la même version avant de relancer l’installation. |
| Aucune icône sur le bureau | Vérifiez que votre session affiche les icônes du bureau et que `xdg-user-dir DESKTOP` désigne un dossier existant, distinct de votre dossier personnel. La commande est fournie par `xdg-user-dirs`. Le menu des applications fonctionne indépendamment du raccourci. |
| Lecture silencieuse | Vérifiez les sorties et la session PipeWire avec prise en charge JACK ou votre serveur JACK. Le lanceur utilise `pw-jack` s’il est disponible. La préécoute au curseur utilise `pw-play`. |
| Montage sans carte son | Lancez `STUDIO_NO_AUDIO=1 genjey-studio` pour monter et exporter hors ligne. |
| Import ou étirement impossible | Vérifiez FFmpeg 8, le protocole `fd` pour les imports MP3 et FLAC et le filtre `rubberband` pour la durée et la hauteur. |

La version 1.0.0 lit les schémas de projet 1 à 15. Conservez une copie complète avant de rouvrir un projet dans une version plus ancienne. Les longues sources se lisent par blocs. Les transformations utilisent jusqu’à 640 Mio de fichiers temporaires. Les plug-ins externes CLAP, VST3 et LV2 ne sont pas pris en charge.

## Désinstallation

Fermez l’application puis exécutez `sudo apt remove genjey-studio`. Vos projets, médias et réglages restent en place. Supprimez le raccourci du bureau si vous l’aviez créé et retirez le favori du dock.

## Licence et code source

Copyright © 2026 Studio contributors. GenJey Studio est un logiciel libre
sous GNU GPL version 3 uniquement (GPL-3.0-only), fourni sans garantie dans
les limites de la loi. Vous pouvez le modifier et le redistribuer sous ces
conditions. Ouvrez le logo puis **Lire la licence GPL v3**, ou exécutez
`studio --license` ou `studio-render --license`.

Dans `/usr/share/doc/genjey-studio/`, consultez `LICENSE`, `NOTICE`, `copyright`,
`LICENSES/`, `THIRD_PARTY_NOTICES.txt`, `ALSA-1.2.15.3.txt` et
`cargo-metadata.json`. Les avis de la bibliothèque standard Rust sont dans
`LICENSES/rust-1.99.0-library.html.gz`. Les sources de cette version, scripts de compilation
et dépendances Cargo sont dans `genjey-studio-1.0.0-source.tar.xz` à
distribuer avec le paquet. Le fichier `README.md` de cette archive décrit la
compilation hors ligne avec le SDK Ubuntu et Rust déjà installés.
