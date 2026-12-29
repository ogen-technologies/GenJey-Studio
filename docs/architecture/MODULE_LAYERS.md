# Couches de modules et prochaines extensions

GenJey Studio 1.0.0 est un monolithe modulaire. Le contrôleur Rust gère le
projet et les commandes d’édition. QML affiche les données et transmet les
gestes. Le moteur fonctionne localement. Les [capacités et limites de la
version stable](../product/V1_RELEASE_GATES.md) précisent les essais matériels
et les formats de plug-ins qui restent à traiter.

| Couche | Modules actuels | Responsabilité | Prochains développements |
|---|---|---|---|
| Modèle musical | domain | Projet canonique, identités, pistes/groupes, clips/notes liés explicitement, prises, scènes/slots, Gain/Pan Read et invariants | Automation clip/effet avec propriété explicite, marqueurs |
| Commandes et cas d'usage | application | Validation, transactions, révisions monotones, undo/redo, registre des commandes, scènes atomiques et ports NRT | Capture des lancements réellement appliqués, modes d’automation et opérations de freeze |
| Préparation audio | graph-compiler, project-worker | Calendriers/graphes/courbes Read préparés hors RT, admission mémoire, annulation des tâches obsolètes | Propriété automation clip/effet, tempo-map, préparation de streaming |
| Contrat RT | realtime-contracts | Horloges distinctes, événements bornés, handles, process spec, demandes et reçus Copy | Adresses/valeurs de paramètres, budgets automation/MIDI et contrats du proxy plugin |
| Exécution sonore | audio-engine | Transport, source unique par piste, Read sample-accurate aligné avec PDC, instruments, inserts, routage et changements de plan avec DSP conservés | Automation clip/effet/override, proxies plugins et streaming |
| Traitements DSP | dsp | Synthé, sampler/rack, gain/pan, EQ/filtre, compresseur sidechain, delay et réverbération | Mesures étendues, qualité resampling et adaptateur stretch/pitch évalué |
| Médias et capture | media, recording, midi-file | WAV/MP3, sources immuables, waveform, capture NRT avec group commit16blocs/20ms et journaux récupérables, sous-ensemble SMF | Qualification du débit disque/duplex et admission writer prêt, streaming read-ahead, FLAC vérifié, prise MIDI bouclée/CC/sustain/punch, export formats supplémentaires |
| Persistance | project-store | Manifeste schema10, journal durable, migrations, récupération et copie autonome vérifiée/fsync | Association média absent, blobs plugins et migrations suivantes |
| Plateforme Linux | platform-linux | Owner natif JACK/PipeWire, ALSA MIDI, files RT et fermeture/quarantaine | Qualification périphériques/duplex, compensation capture mesurée, sync externe séparée |
| Présentation native | ui-model, desktop Session/bridge et Qt Quick | Projections cohérentes, menus de clips/scopes/focus, navigation souris/clavier et zoom ancré communs, effets directs, timeline/piano/pas/mixer/pistes/scènes | Magnétisme/poignées trim-fades, automation accessible, navigateur local, éditeur waveform et prise composite améliorés |
| Plugins isolés, à développer | plugin-protocol/host, scanner/worker, adapters/clap puis vst3/lv2 | Catalogue approuvé, lifecycle, IPC borné, fallback aligné, paramètres/état/GUI | CLAP complet avec effet/instrument externes et fixtures crash/timeout ; VST3 et LV2 ensuite |
| Composition et rendu | apps/desktop, apps/render | Assemblage/injection ; moteur commun et processors privés ; WAV16/24/float32, TPDF, fenêtre exacte du mix, queues naturelles/fixes | Stems/politique des traitements partagés, normalisation, freeze source restaurable |
| Vérification et livraison | xtask, packaging/ubuntu, tests/rapports | Commandes reproductibles, profils distincts, paquet et preuves liées au SHA | Install/uninstall natifs, Orca, DPI multi-écrans, mesures H0 et campagne UX |

Ordre utile après les scènes atomiques M4-B1 : capture appliquée →
automation Read/override puis Touch/Latch/Write → MIDI/capture et outils audio
restants → CLAP/stretch/freeze/export → qualification V1 → VST3/LV2.

Le premier parcours V1 reste importer un WAV/MP3, Delay puis Reverb, dupliquer,
déplacer, sauvegarder/réouvrir et exporter. Les inserts appartiennent à la piste ;
« Isoler + FX » rend les traitements de la copie indépendants. Le rendu courant
porte sur l'Arrangement ; les lancements non capturés ne sont pas inclus.
