# Échange de fichiers MIDI dans GenJey Studio 1.0.0

## Importer

**Importer → Notes MIDI** ouvre les fichiers SMF 0 ou 1 à division PPQ.
Chaque couple piste et canal contenant des notes ou des CC devient une piste
de synthé. Une partie ne contenant que des CC doit avoir une durée positive.
Une seule annulation retire le lot. Rétablir restaure les mêmes identités.
Le fichier d’origine est conservé.

| Mode | Contenu retenu |
|---|---|
| Strict, sélectionné au départ | Notes et contrôleurs 7 bits, dont la pédale CC64. Les programmes, le pitch bend, les pressions et les messages SysEx provoquent un refus de l’import. |
| Notes seules | Les contrôleurs et les autres données de jeu non prises en charge sont écartés et comptés dans le rapport. |

Le tempo et la métrique du projet restent en vigueur. Les métadonnées sont
comptées. Studio ne reproduit pas une carte de changements de tempo et
n’exécute aucun SysEx. Les positions absolues sont arrondies une seule fois
à la grille interne de 960 000 ticks par noire.

La durée physique d’une note va jusqu’au relâchement. En lecture, CC64
à partir de 64 maintient les notes relâchées sur le canal principal. Les
contrôleurs sont modifiables dans l’onglet **CC** du piano. Les copies liées
partagent leurs modifications. Les autres contrôleurs peuvent être transmis
à la destination MIDI choisie. Voir le [guide de production](PRODUCTION_GUIDE.md).

Une attaque de vélocité nulle vaut fin de note. Les unissons sont appariés
dans l’ordre d’arrivée par piste, canal et hauteur. Une fin orpheline, une
note inachevée ou une durée nulle fait refuser le lot entier. Le rapport
détaille aussi les vélocités de relâchement non nulles écartées.

## Exporter

**Exporter → Pattern MIDI** écrit le motif complet en SMF 0 depuis zéro.
Choisissez le canal de destination de 1 à 16. Les notes et les contrôleurs
du canal principal le suivent. Les autres CC gardent leur canal. Une fusion
ambiguë de deux canaux est refusée. À position identique, les CC sortent
dans leur ordre d’origine, suivis des fins de notes puis des attaques.
L’export refuse les fins d’unissons que le lecteur ne pourrait pas réassocier
dans l’ordre d’origine.

La position dans l’arrangement, les réglages locaux de clip, l’instrument,
le mixage et les départs restent dans Studio. Le tempo et la métrique du
projet sont constants dans le fichier. Le rapport indique le tempo arrondi
à la microseconde par noire.

À 9 600 PPQ, un tick MIDI représente 100 ticks internes. **Exact** exige
des positions et une fin de motif exactement représentables. **Round**
permet un écart maximal de 50 ticks internes par position et de 100 par
durée. Le rapport indique les changements et l’erreur maximale. Une durée
arrondie à zéro est refusée. Le motif d’origine reste intact. Choisissez
un nouveau fichier de destination.

## Limites

- Source de 8 Mio au plus, 256 pistes SMF, 64 parties, un million d’événements examinés.
- Jusqu’à 4 096 notes et 4 096 CC par motif, 100 000 notes et 100 000 CC par projet.
- Les limites de 128 pistes, 2 000 clips et 16 voix par instrument s’appliquent après import.
- Division PPQ de 1 à 32 767. SMF 2, SMPTE, RMID, MIDI 2 et MPE restent hors périmètre.

## Ligne de commande

```text
studio-render midi-demo DOSSIER_NOUVEAU
studio-render import-midi PROJET SOURCE.mid [--notes-only]
studio-render inspect PROJET
studio-render export-midi PROJET CLIP_ID SORTIE.mid [--exact|--round] [CANAL1..16]
```

La commande `inspect` indique les identifiants de clips. Le rapport MIDI
complet reste accessible dans l’interface.
