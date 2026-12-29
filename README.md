<p align="center">
  <img src="docs/images/genjey.png" width="480" alt="GenJey Studio">
</p>

# GenJey Studio

Station de travail audio et MIDI libre pour **Ubuntu**. Montez plusieurs morceaux, enregistrez des prises, programmez des instruments et exportez un mix WAV. L’interface Qt Quick et l’outil de rendu en ligne de commande partagent le même moteur Rust. Les projets restent sur votre ordinateur.

**Version stable 1.0.0** · Ubuntu 26.04 amd64 · [GNU GPL v3 uniquement](LICENSE) · [English quick start](docs/QUICK_START.en.md)

[Télécharger](https://github.com/ogen-technologies/GenJey-Studio/releases) · [Installer](#installer-sur-ubuntu) · [Premier montage](#premier-montage) · [Compiler](#compiler-depuis-les-sources) · [Contribuer](CONTRIBUTING.md) · [Changements](CHANGELOG.md)

![Arrangement de cinq pistes avec éditeur de forme d’onde, console de transport et réglages d’effets](docs/images/fenetre.png)

## Ce que vous pouvez faire

| Travail | Outils disponibles |
|---|---|
| Monter | Import WAV, MP3 et FLAC, déplacement entre pistes, coupes, fondus, inversion, réglage indépendant de la durée et de la hauteur |
| Composer | Piano roll, séquenceur pas à pas, synthétiseur, sampler, batterie, import et export MIDI, scènes et lanceur de clips |
| Enregistrer | Entrées audio JACK et MIDI ALSA, métronome, décompte, punch, boucles et assemblage de prises |
| Mixer | Console, groupes, bus, départs, onze traitements internes, sidechain et automation Read, Touch, Latch et Write |
| Contrôler le mix | Moniteur F9, spectre, sonie en LUFS, crêtes, corrélation stéréo et comparaison en mono |
| Masteriser | Analyse des pistes et des samples, traitement stéréo automatique, comparaison A/B sur tout le morceau, boucles et rapport avant/après |
| Livrer | WAV stéréo PCM 16 ou 24 bits et float32, plage temporelle, dither, pistes séparées et copie autonome du projet |

La version 1.0.0 limite un projet à **128 pistes au total, bus et groupes compris, 2 000 clips et une heure**. L’hébergement de plug-ins CLAP, VST3 et LV2 reste à développer. La qualification des interfaces physiques, des sessions Wayland et X11 et du lecteur d’écran Orca est en cours. Consultez les [capacités et limites de la version stable](docs/product/V1_RELEASE_GATES.md).

## Installer sur Ubuntu

**Ubuntu 26.04 LTS · amd64 (Intel ou AMD 64 bits).** Le paquet installe GenJey Studio, son icône et son lanceur. APT se charge des dépendances. Vous pouvez ensuite utiliser le logiciel sans conserver les sources.

### Télécharger et installer

1. Dans les [versions GitHub](https://github.com/ogen-technologies/GenJey-Studio/releases), ouvrez la section **Assets** de la version **1.0.0**. Téléchargez `genjey-studio_1.0.0_amd64.deb` et `genjey-studio-1.0.0.sha256` dans le même dossier. L’archive `genjey-studio-1.0.0-source.tar.xz` sert à [compiler le logiciel](#compiler-depuis-les-sources).
2. Dans **Fichiers**, ouvrez ce dossier, puis faites un clic droit dans une zone vide et choisissez **Ouvrir dans un terminal**.
3. Exécutez les deux lignes ensemble. La vérification ignore l’archive source si elle est absente. En cas d’échec, téléchargez de nouveau les fichiers de la même version.

```sh
sha256sum --check --ignore-missing genjey-studio-1.0.0.sha256 &&
  sudo apt install ./genjey-studio_1.0.0_amd64.deb
```

### Lancer et épingler au dock

Appuyez sur **Super**, cherchez **GenJey Studio**, puis cliquez sur son icône. Pour la garder dans le dock, faites un clic droit dessus et choisissez **Épingler au Dash**, **Épingler au tableau de bord** ou **Ajouter aux favoris**, selon votre session. Si un ancien raccourci de développement est encore épinglé, retirez-le d’abord.

La commande `genjey-studio` ouvre la même session que l’icône. Le lanceur retrouve un projet existant dans `~/studio-project`. Sinon, il ouvre `GenJey Studio/Session` dans votre dossier Musique ou, à défaut, dans votre dossier personnel. **Ctrl+O** ouvre un autre projet. Si vous utilisiez `./scripts/run-local.sh` sans argument, ouvrez le dossier `projects/mon-premier-son` du dépôt.

### Ajouter un raccourci sur le bureau

Cette étape est facultative. Sous Ubuntu avec les icônes du bureau activées, exécutez ces lignes **sans sudo**. La commande utilise le nom réel du dossier Bureau, quelle que soit la langue du système.

```sh
desktop=$(xdg-user-dir DESKTOP) &&
  [ -d "$desktop" ] && [ ! "$desktop" -ef "$HOME" ] &&
  install -m 755 -t "$desktop" /usr/share/applications/io.github.ogensec.genjeystudio.desktop
```

Sur le bureau, faites un clic droit sur le nouveau raccourci et choisissez **Autoriser l’exécution** ou **Autoriser le lancement**. Si le dossier Bureau est désactivé, la commande s’arrête sans copier de fichier. Le menu des applications et le dock restent disponibles.

### Vérifier ou désinstaller

- **Version installée** — `genjey-studio --version` doit afficher **1.0.0**. L’ancienne commande `studio` reste disponible.
- **Audio** — utilisez PipeWire avec la compatibilité JACK ou un serveur JACK actif. Pour monter et exporter sans périphérique, lancez `STUDIO_NO_AUDIO=1 genjey-studio`. [Aide Ubuntu et dépannage](packaging/ubuntu/README.md#dépannage).
- **Désinstallation** — fermez l’application et lancez `sudo apt remove genjey-studio`. Vos projets, médias et réglages restent en place. Supprimez manuellement le raccourci du bureau si vous l’avez créé.

## Premier montage

1. **Ctrl+N** crée un projet. **Ctrl+I** importe deux titres sur deux pistes distinctes.
2. Cliquez sur la règle pour placer la tête de lecture. **Espace** lance la lecture. Un second appui l’arrête et ramène la tête à ce point. Le bouton **Pause** conserve la position atteinte.
3. Sélectionnez un clip et appuyez sur **S** pour le scinder au curseur. Le clic droit propose aussi **Couper ici**. Glissez le centre pour déplacer le clip, un bord pour le rogner et un coin supérieur pour régler le fondu.
4. Appuyez sur **F8** pour ouvrir **Pistes et effets** dans une fenêtre indépendante. Pour traiter les deux morceaux ensemble, cliquez sur **Relier des pistes**, cochez les deux sources et choisissez **Créer et relier**. Ajoutez vos effets sur la tranche sélectionnée. **Ctrl+S** sauvegarde le projet.
5. Cliquez sur **Exporter** ou appuyez sur **Ctrl+E**. Choisissez **Studio** pour un WAV stéréo à 48 kHz en PCM 24 bits. Pour comparer un raccord, mettez en pause, placez le curseur et choisissez **Écouter au curseur**. **Réf. d’écoute** conserve la fréquence du moteur en flottant 32 bits. Les autres formats convertissent le mix à la fréquence demandée après les effets. Choisissez un nouveau nom et cliquez sur **Exporter le WAV**. [Comparer les formats et les réglages](docs/product/PRODUCTION_GUIDE.md#exporter-un-mix).
6. Appuyez sur **F7** pour analyser le morceau. Cliquez sur la forme d’onde à l’endroit voulu et appuyez sur **Espace**. Glissez sur un refrain pour l’écouter en boucle et passez de **A** (mix) à **B** (master) pendant la lecture. Choisissez un nouveau nom puis **Exporter le master**. [Guide du mastering automatique](docs/product/PRODUCTION_GUIDE.md#mastering-automatique).

![Fenêtre Pistes et effets avec deux inserts et la commande Retirer à droite du nom de l’effet](docs/images/table-mixage.png)

**Retrouver un passage.** Sélectionnez les clips, puis cliquez sur **Cadrer** au-dessus des pistes. Les flèches sous le montage rétablissent vos cadrages précédents sans déplacer la tête de lecture.

**Adoucir une coupe.** Glissez une poignée orange en bas de la forme d’onde de l’éditeur. Pour un réglage précis, passez des noires aux millisecondes. L’inspecteur propose **5 ms**, **50 ms** et **Sans**.

**Contrôler le mix.** Appuyez sur **F9** ou cliquez sur **Mesure** dans la tranche Master de **F8**. Lancez la lecture avec **Espace**, survolez le spectre et cliquez sur **Écouter en mono** pour vérifier si des éléments disparaissent. La sortie du moniteur repasse en stéréo à l’arrêt ou à la fermeture. [Lire les mesures](docs/product/PRODUCTION_GUIDE.md#contrôler-le-master-en-lecture).

![Moniteur du master, spectre et niveaux pendant une écoute mono](docs/images/moniteur-master.png)

**Mixer sur un autre écran.** Glissez la barre de titre de **Pistes et effets** pour déplacer la fenêtre, puis ses bords pour la redimensionner. Dans cette fenêtre, **Ctrl+F** cherche une piste et **F4** affiche ou masque ses inserts. Sélectionnez un insert et cliquez sur la corbeille **Retirer**. **Ctrl+Z** le remet à sa place avec ses réglages. Le bouton **Projet** ramène le montage au premier plan. **F1** ouvre une aide avec recherche dans les deux fenêtres.

**Lire la forme d’onde.** Le zoom détermine le détail du tracé de tous les clips. Dans l’éditeur du bas, choisissez **×1** pour ouvrir les options de hauteur, de stéréo et d’énergie RMS. Les réglages restent locaux et ne modifient jamais le son. Après un zoom manuel, passer d’un clip à l’autre conserve la durée par pixel. **Tout** recadre le clip.

**Effets.** Cliquez sur **+ FX** dans l’en-tête de piste pour ajouter un effet. Le bouton **FX** donne accès aux quatre emplacements et à leur réglage principal. Cliquez sur le nom de l’insert ou appuyez sur **F5** pour ouvrir ses commandes détaillées. Pour une longue réverbération, cliquez sur **+ Reverb 2**, puis **Reverb 2 → Immense**. **Durée** règle la décroissance de 0,2 à 20 s indépendamment de **Taille**. Sur un ancien insert, **Reverb 2 · 12 s** permet de comparer avec le son d’origine grâce à **A/B**. À l’export, gardez la résonance **Naturelle**. Choisissez **Delay ping-pong** pour alterner les échos entre les canaux. **Tap** règle le délai au rythme de vos clics. **F6** ouvre neuf chaînes et vos réglages personnels. [Guide des effets et des retours](docs/product/PRODUCTION_GUIDE.md).

**Égaliser une piste.** Dans **F5 → EQ paramétrique**, cliquez dans une zone libre du graphique pour ajouter un point. Glissez-le horizontalement pour la fréquence et verticalement pour le gain. La molette règle le Q. Un clic droit change le filtre. Les sept bandes tiennent dans un seul insert. Pendant la lecture, le fond bleu affiche le spectre à l’entrée de cet insert.

![Trois bandes et leur réponse cumulée dans l’éditeur de GenJey Studio](docs/images/eq-7-bandes.png)

**Compresser.** Dans **F5 → Compresseur**, glissez le point turquoise pour déplacer le seuil et la poignée orange pour changer le ratio. Le menu **Détecteur** choisit la piste qui déclenche la compression. [Régler l’EQ et le compresseur](docs/product/PRODUCTION_GUIDE.md#travailler-sur-la-courbe-de-légaliseur).

![Reverb 2 réglée sur 20 secondes](docs/images/reverb2.png)

**Espace de travail.** **Ctrl+F** cherche dans la bibliothèque. **Ctrl+Maj+O** ouvre les projets favoris. Glissez sur la miniature sous les pistes pour vous déplacer en cours de lecture. Dans l’éditeur audio, **Extrait** cadre une ou plusieurs mesures à partir de la tête. **F4** agrandit ou restaure le montage. Redimensionnez les panneaux en glissant leurs séparateurs. Un double-clic rétablit leur taille automatique. Vous pouvez les rouvrir avec les trois boutons en bas à droite.

Un clic droit sur le nom d’une piste propose **Supprimer la piste**. **Ctrl+Z** annule l’opération. Le [guide de montage](docs/product/QUICK_START.md) détaille les raccourcis, la synchronisation, les effets et la récupération.

**Projets existants.** Conservez une copie du dossier complet avant une mise à niveau et fermez toute autre instance qui l’utilise. La version stable 1.0.0 inclut les effets graphiques, le mastering F7, la console F8 et le moniteur F9. Elle lit les schémas 1 à 15. Les anciens programmes plafonnés à 64 pistes ne peuvent pas rouvrir des projets plus grands. Les effets classiques utilisent le format 12, Space, Ping-pong, Chorus et Phaser le format 13, Reverb 2 le format 14 et le nouvel EQ multibande le format 15. Ces formats peuvent également être présents dans le journal de récupération.

## Compiler depuis les sources

Depuis l’archive distribuée, décompressez `genjey-studio-1.0.0-source.tar.xz` et ouvrez le dossier `genjey-studio-1.0.0`. Cette archive inclut les sources Cargo verrouillées. Avec le SDK et Rust installés, elle se compile sans accès au registre.

Pour travailler depuis Git, récupérez le dépôt principal et conservez ses liens symboliques.

```sh
git clone https://github.com/ogen-technologies/GenJey-Studio.git genjey-studio
cd genjey-studio
```

Installez les [prérequis du SDK Ubuntu et Rust 1.99.0](BUILDING.md#environnement-ubuntu-2604-amd64), puis lancez depuis la racine contenant `Cargo.toml`.

```sh
cargo xtask doctor
cargo build --locked --release -p studio-desktop -p studio-render
./target/release/studio-desktop "$HOME/MonPremierMix"
```

Si PipeWire requiert son adaptateur JACK, préfixez la dernière commande par `pw-jack`. Le [guide de compilation](BUILDING.md) couvre aussi le rendu sans Qt, les tests et le lanceur local. Le script `./scripts/run-local.sh` attend un paquet déjà construit dans `dist/`.

## Documentation et contributions

- [Montage et raccourcis](docs/product/QUICK_START.md) · [Prises, mixage et projets](docs/product/REFERENCE.md) · [Échange MIDI](docs/product/MIDI_FILES.md)
- [Automation et exports](docs/product/PRODUCTION_GUIDE.md) · [Architecture](docs/architecture/EXECUTION.md) · [Feuille de route](docs/product/V1_RELEASE_GATES.md)
- [Proposer une modification](CONTRIBUTING.md) · [Signaler un problème](https://github.com/ogen-technologies/GenJey-Studio/issues) · [Signaler une vulnérabilité en privé](SECURITY.md)
- [Préparer une distribution](RELEASING.md) · [Historique des versions](CHANGELOG.md)

## Licence

Copyright © 2026 Studio contributors. GenJey Studio est un logiciel libre sous **GNU GPL version 3 uniquement** (`GPL-3.0-only`), fourni sans garantie dans les limites prévues par la loi. Vous pouvez l’utiliser, l’étudier, le modifier et le redistribuer selon la [licence complète](LICENSE).

La [notice de distribution](NOTICE) précise les droits MIT antérieurs, les illustrations, les exemples et les fichiers de test CC0. Les [composants tiers](docs/THIRD_PARTY_NOTICES.txt) conservent leurs licences. Vos compositions et enregistrements restent soumis aux droits de leurs auteurs respectifs. Le logiciel ne vous accorde aucun droit sur les morceaux que vous importez.
