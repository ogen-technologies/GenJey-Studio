# Prises, mixage et projets

[Premier montage](QUICK_START.md) · [Automation et rendu](PRODUCTION_GUIDE.md) · [Formats MIDI](MIDI_FILES.md)

## Choisir une source sonore

Une piste audio lit des clips placés dans l’arrangement. Une piste instrument joue des motifs de notes. Le piano, la grille de pas et la liste modifient les mêmes notes. Utilisez **Dupliquer** pour une variante indépendante et une copie liée pour propager une correction à plusieurs emplacements.

Le synthétiseur propose sinus, dent de scie et carré, enveloppe ADSR et filtre passe-bas. Le sampler et la batterie utilisent vos WAV. Les instruments disposent de 16 voix chacun, partagées entre les pads d’un même rack. Lisez la portée indiquée avant de modifier un programme commun à plusieurs clips.

**Tous les clips** se parcourt avec les flèches et les touches de page. Entrée révèle la sélection. **Ctrl+P** ouvre la palette des commandes et **F1** rappelle les gestes.

## Enregistrer une prise

Dans **Entrée audio**, choisissez les ports JACK, le format mono ou stéréo et la piste. Vérifiez le niveau d’écoute avant d’activer le retour. Le bouton de métrique du transport règle la mesure et le métronome. Son clic est absent de la prise brute et de l’export WAV.

- Le **décompte** prépare le premier temps. Le **pré-roll** permet de réécouter ce qui précède la prise.
- Le **punch** délimite la plage enregistrée. Hors boucle, la lecture continue après la sortie. En boucle, vérifiez la plage sur chaque passage.
- Dans **Prises / comp**, choisissez les passages à garder et les transitions entre eux. Une annulation restaure le montage et conserve les sources.
- Avant de fermer, attendez la finalisation de la prise puis la confirmation de sauvegarde. La durée reçue, l’écriture et la synchronisation du média correspondent à des étapes différentes.

Pour le MIDI, sélectionnez dans **MIDI** le port ALSA, le canal et la piste instrument, puis activez le retour et armez la prise. La revue des passes conserve les journaux dans `recordings/`. Les notes encore tenues sont fermées à la fin de la plage. L’outil `studio-render recover-midi DOSSIER_PRISE` inspecte le préfixe lisible du journal. Pour reprendre une passe, ouvrez **MIDI → Passes** dans le projet d’origine.

## Travailler avec le lanceur

Dans **Lanceur**, créez une scène, copiez un clip dans sa cellule et choisissez le déclenchement immédiat, à la noire ou à la mesure. Lancez le transport puis la scène. Les cellules vides laissent la piste inchangée. Une cellule **Stop** demande un arrêt explicite. En pause, le déclenchement attend la reprise.

**Prise de scènes** mémorise les lancements et les arrêts appliqués par le moteur. Validez la passe pour retrouver ces régions dans l’arrangement. L’export tient compte des régions actives. Pour retrouver le montage précédent, désactivez-les.

## Mixer

**F3** ouvre la console. **Pistes / FX** donne accès aux inserts. L’ordre des effets change le résultat. Utilisez le bypass pour écouter la différence au même endroit du morceau. Les six traitements internes couvrent le filtre, la saturation, le délai, la réverbération, l’égalisation et la compression.

| Besoin | Geste |
|---|---|
| Donner une réverbération à un seul clip | Sélectionnez **Isoler + FX**, puis ajoutez la réverbération sur la piste créée |
| Organiser plusieurs pistes | Créez un groupe. La coupure du groupe conserve les réglages individuels |
| Traiter un ensemble de pistes | Créez un bus et choisissez-le comme sortie des pistes dans **Routage** |
| Partager un écho | Créez un départ vers un retour et réglez le niveau envoyé par chaque piste |
| Atténuer la basse au passage de la batterie | Choisissez la batterie comme entrée de détection du compresseur de basse |
| Libérer des ressources | Utilisez **Projet → Geler la piste après effets**. La source reste disponible pour la restauration |

## Sauvegarder et déplacer un projet

Conservez ensemble `project.json`, `previous.json` lorsqu’il existe, `journal.bin`, `media/` et `recordings/`. Un média manquant conserve sa référence. Pendant une récupération, travaillez sur une copie intégrale du dossier fermé. **Préparer une copie autonome** vérifie les médias actifs et crée une nouvelle destination pour échanger le projet. Pour archiver aussi les prises écartées et les journaux, gardez le dossier complet.

## Essayer les démos

Depuis une copie des sources, créez un dossier neuf par commande. Pour préserver les exemples de référence du dépôt, ouvrez les démos générées dans un dossier de travail.

```sh
cargo run --locked -p studio-render -- samples-demo demo-generated/samples
cargo xtask run demo-generated/samples
```

Remplacez `samples-demo` et le nom du dossier selon le parcours à explorer.

| Commande | Sujet |
|---|---|
| `reference-demo` | Arrangement de cinq pistes avec formes d’onde |
| `midi-demo` ou `midi-recording-demo` | Échange MIDI ou journal de prise |
| `capture-demo`, `loop-capture-demo`, `punch-demo`, `takes-demo` | Enregistrement et assemblage |
| `effects-demo`, `routing-demo`, `groups-demo`, `mixing-demo` | Inserts, bus, groupes et compression |
| `launcher-demo` ou `scenes-demo` | Déclenchement quantifié |
| `automation-demo` | Variations de niveau, de panoramique et export |
