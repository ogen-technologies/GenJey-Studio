# Exécution et ownership au socle

`domain -> realtime-contracts` pour le temps ; `application -> domain`.
`dsp -> realtime-contracts`, `audio-engine -> dsp + realtime-contracts + rtrb`.
`graph-compiler -> domain + media + audio-engine + dsp`. `project-store` implémente le
port application. `project-worker` assemble stockage/médias/compilation sans
Qt/JACK. `platform-linux` adapte JACK au moteur et fournit les identités fraîches
via le port application. `desktop` assemble ces
ports avec CXX-Qt ; `render` assemble sans Qt. Pas de SQL, Qt ou JSON dans le moteur.

Le contrôleur Rust est hébergé sur le thread GUI au socle. Ses éditions sont
atomiques, enum sérialisable, 128 snapshots undo maximum, révisions monotones.
L'allocateur d'identités reste au high-watermark après undo. I/O, décodage,
préparation et rendu sont exécutés par un worker non RT. Huit crédits couvrent
requêtes, travail en cours et résultats non consommés ; admission avant mutation.
Tags session/révision/époque/fréquence contrôlés à la réception. Les anciennes
préparations sont annulées sans supprimer les demandes de journal. Une ancienne
sauvegarde ne nettoie pas une édition plus récente. Voir M1-WAVE2 pour saturation,
erreurs et annulation. La fermeture garde la boucle Qt active jusqu'aux résultats
admis et au nettoyage d'export ; aucun join GUI. Un processus peut toujours être
tué par l'OS : seules les révisions confirmées durables sont garanties récupérables.
Le QML projette les données, ne possède aucun deuxième projet/mixer. La projection
JSON ne change qu'après édition ou résultat qui modifie le modèle/cache ; sélection,
transport et métriques scalaires sont séparés et décimés à 30 Hz.
Waveforms min/max mises en cache hors callback ; géométrie canvas ciblée au clip.
La scène dense et la liste sémantique exhaustive sont critères M0/M6 restants.

Le moteur possède ses buffers et chaque plan exclusivement. Les plans sont
préparés hors RT. Deux files SPSC rtrb de capacité huit portent les plans et
retraits : chaque envoi réserve un crédit ; huit crédits épuisés donnent le plan
à l'appelant. Adoption au début du bloc, révision strictement supérieure et époque
identique. Les plans retirés ou périmés reviennent au contrôleur, qui les détruit.
Après arrêt backend, les messages non consommés sont détruits hors RT. Aucune
instance DSP mutable n'est partagée avec le rendu offline.

JACK reçoit un Box Context stable. Seul le callback process accède aux UnsafeCell
moteur/consumer, selon la sérialisation JACK. Les callbacks de configuration/xrun/
shutdown utilisent les champs immuables/atomiques. Aucune implémentation artificielle
Send/Sync sur handles natifs. Le contrôle ferme/désactive le client avant de libérer
Context ou Library. API chargée dynamiquement, JackNoStartServer. Quantum >4096,
fréquence modifiée ou buffer NULL : erreur de callback et état de reconfiguration,
aucun déchargement natif dans le callback. Les connexions sont relues hors RT.

AudioControl est un service persistant : son propriétaire crée les handles !Send,
appelle JACK et les détruit. GUI : try_send, try_recv et cache borné via try_lock.
Huit crédits incluent opérations et résultats non consommés ; fermeture atomique
hors file, serial invalidant les anciennes admissions. Une requête reçue après
close repasse par cleanup avant interprétation. Cache invalidé avant chaque Started.
Le callback adopte une fois puis applique le transport tagué et renvoie un ACK Copy.
La GUI n'anticipe pas cet acquittement ; un transport déjà appliqué reste un fait
après une édition du même lifecycle. Le délai5s indique une attente, sans annulation
native, nouveau propriétaire ou join GUI. Quiescence incertaine garde la lease et
les ressources jusqu'à fin du processus. Voir CONTROL-03 et son handoff/fixtures.

Temps : 960 000 ticks/quart, i64 signé, arrondis symétriques par i128. Le calendrier
utilise TransportPosition qui peut boucler ; EngineFrame reste monotone. Les clips
audio référencent des plages source immuables. B(f)=BeatTime::from_frames(f,FsSource)
et longueur=B(offset+length)-B(offset). Une découpe conserve exactement l'origine
musicale dérivée start-B(offset), donc la phase de resampling à Fs moteur. Durée
compilée depuis les bornes absolues communes. Un changement de tempo conserve
la durée physique source, sans prétendre du stretch. Les placements restent musicaux.

Mix somme stéréo sans limiter ; mono dupliqué, pan equal-power compensé à unité
au centre. Fondus linéaires en samples ; les clips simultanés se somment. Export
révision figée, instance moteur indépendante, PCM16 saturation explicite sans dither.
Les plans ont un arbre d'intervalles préparé pour visiter la fenêtre active.
Les tests instrumentent allocations et frees Rust de process/adoption/rejet ; ils
ne mesurent pas toutes les allocations transitives des bibliothèques natives.

Le journal contient des snapshots autonomes avec identités et révisions : longueur,
sequence et checksum sont validés hors RT, dépendances synchronisées avant reçu.
Recovery restitue la dernière révision complète sans double replay. Append archive
les octets d'une fin tronquée avant réparation. Save conserve une ancre et les
références historiques nécessaires aux médias absents/undo. Le plafond 256 MiB et
la compaction conservatrice sont des limites explicites ; les archives de recovery
ne sont pas purgées automatiquement. Un seul processus écrivain par projet.

Admission 512 MiB par préparation n'est pas un budget mémoire global. Aux huit
publications RT s'ajoutent jusqu'à huit résultats worker et une préparation/rendu
en cours, plus snapshots undo et waveforms. Le streaming et la gestion globale
de caches restent AUDIO-02 ; les limites en nombre bornent ces allocations sans
promettre qu'un projet maximal convient à toute machine.

## Première composition musicale

Modèle3 (migration1/2 préservée) : les clips Notes référencent un pattern indépendant et la piste Instrument
un device interne. Piano, pas et liste sont des projections sans note mutable QML.
Positions musicales converties une fois vers frames absolues ; événements sample
exacts triés off-before-on et identités clip/note. Synth16voix/sine/PolyBLEPsaw/square,
ADSR et filtre1pôle. Le gain clip est par voix ; la vélocité reste un entier MIDI.
Calendrier/index préparés,4096notes/piste,100000/projet,<=480événements dans une
fenêtre4096samples et32crédits de réconciliation. Densité excessive refusée hors RT.
Seek/boucle reset et chase notes traversantes, tails coupées ; pause fige état.
La publication compatible(device+programme exact borné+époque/Fs) échange les Box vers plan
retiré, conserve DSP et réconcilie notes actives. Rendu possède ses processors.
L’indexation et le tri sont bornés ; aucun budget H0 n’est déduit des tests unitaires.
Les notes ajoutent calendars, events et scratch(64×4096×2floats maximum) aux
buffers média ;512MiB reste le budget médias par préparation, pas RAM totale.
Manifest/record32MiB, journal256MiB, migrations préservent les originaux1/2.
Limites complètes et politique d’erreur bornée : M2-FIRST.

Sampler/rack : les banques de sources WAV originales sont immuables et partagées
par Arc uniquement hors RT ; voix/états appartiennent à chaque processor. Le rack
possède16voix globales et au plus16pads, un seul pattern canonique. La factory
contrôle hash et dimensions WAV avant allocation de frames, puis valeurs finies±16.
Admission512MiB : audioclips + banques uniques + coexistence Vec/Arc ; ce plafond
n'est pas un budget RSS global. Clé exacte Box<[u32]> préparée hors RT,≤512mots,
incluant paramètres, IDs, mappings, hash complet et metadata ; rack maximum498mots.
Un changement de pad relance le device rack entier, comme affiché par l'éditeur.
L'import IO est borné1..16fichiers puis une seule commande, sans rack partiel en
cas d'erreur ; fermeture asynchrone finit l'import admis et son journal. Voir M2-SAMPLES.

## Projections GUI0.6

Session possède CanonicalPresenter via RefCell sur GUI/contrôle ; il indexe
ProjectId/révision/génération et prépare les résumés, un détail exact sélectionné
et les aperçus agrégés. SourcePeaks/media_generation invalident le cache média.
Les commandes de présentation sont préparées une fois ; aucun cache n'est un
second document éditable. Source JSON et DTO restent hors callback.

Le bridge émet presentationCommitted seulement après tous les setters associés.
Main publie une seule présentation cohérente et réutilise le projet parsé lors
d'une sélection. Poll/position/mètre n'émet pas ce signal. Canvas par lane
visible, surfaces limitées à l'intersection ; curseur séparé, ClipList virtualisée
complète et sémantique. Gesture possède identité/session/révision hors delegates,
avec annulation avant mutation. Voir UI02.md et le rapport7fc95e2 pour les limites.

## Monitoring MIDI0.7

MidiControl possède le driver ALSA `!Send` sur son propriétaire nonRT distinct
de JACK. Factory, découverte, souscription, purge, lecture et destruction y
restent. GUI envoie des requêtes bornées et lit un cache par try_lock ; un reçu
numéroté confirme la fin de découverte, succès ou erreur. Ouverture d'un projet
sans souscription ; source et couple piste/device choisis explicitement.

Le sender unique alimente une SPSC256 réservant64fins de notes. Callback : au
plus64paquets par bloc matériel nonvide et budget séquencé480+32chase par
instrument, subdivisions incluses. Live et séquence partagent le même DSP/pool
de16voix ; leurs resets et états de pause restent distincts. Rendu offline
sans ingress, instances privées. Retrait des endpoints sur leurs propriétaires
après quiescence. ACK estampillé, cause estampillée et cut_if_serial empêchent
une fin native périmée d'inhiber une activation plus récente. Aucun join GUI,
second propriétaire pour contourner un FFI bloqué, ou libération sur callback.
Contrat exact et plafonds : M2-LIVE-MIDI.md ; preuves f24e1f7. Ports matériels
et latences non qualifiés ici, réception native à offset0 au prochain bloc.

## Pistes et inserts0.8

Une piste contient solo et la liste ordonnée DeviceId d'au plus4inserts, indépendants
de son instrument. Schéma3 avec migration stricte1/2→3 et backup byte-exact avant
écriture ; le préfixe historique migration-v1 demeure pour les backups immuables
adressés par contenu, y compris les sources2. Le renderer compile des pistes
même vides et leur ordre visuel reste indépendant de l'ordre stable du mix.

Raw audio (gain/fades de clip) et voix instrument partagent la même somme de
piste. Les segments loop se rassemblent avant un appel par insert/bloc matériel,
puis gain/pan/mute calculé avec solo avant Master. Aucun graphe/bus/PDC général
n'est implicite. Filtre1pôle, tanh Drive et delay stéréo sont des factories horsRT
implémentant le contrat minimal RtProcessor. Jusqu'à64MiB d'étatFX plus scratch
64×4096×stéréo et dry sont préalloués et inclus dans l'admission512MiB avec médias.

Publication : TrackId puis DeviceId+program_key exact préservent les processors
compatibles par swap vers le plan retiré ; aucune destruction en callback.
Bypass reste alimenté, transition64samples, clé exclut bypass. Changement de
paramètres remplace seulement cet insert, pas l'instrument. Seek reset O(1) par
compteur de validité delay ; loop préserve sa queue ; pause fige les notes
séquencées mais permet les queues et le live. Panique MIDI ne coupe pas les queues
FX partagées. Erreur d'insert rend silencieuse la piste concernée et incrémente
invalid_blocks/effect_failures ; backend expose ce compteur, export refuse une
publication finale. Fin musicale fournie explicitement, y compris clips Notes
vides ; queues ajoutées ≤10s releasecomprise (delay individuel≤8s).

Copies de pistes recréent toutes identités éditables (notes/pads/inserts inclus),
partagent seulement médias immuables. Suppression conserve ces médias. Isolation
recopie les réglages mais crée un DSP initial propre ; chevauchement avec Drive
actif ou queue d'un filtre/delay avant Drive actif sur piste multiclip est refusé
pour éviter un changement de somme nonlinéaire silencieux. Les commandes UI
portent la génération du projet ; la sélection de piste ne réarme pas le MIDI.

## Routage0.9

Schéma4 contient RoutingGraph canonique, ports Audio stéréo typés et connexions
main/send persistantes. Bus somme avant ses inserts ; taps pré/post mix et gates
solo calculés horsRT par connexion. Topologie et additions par identités stables.
PreparedRouting reste indépendant du domaine. Rings PDC et dry aligné préalloués,
latence de chemin8192frames maximum, effets+rings64MiB. Compiler facture aussi
les banques samples puis rings au budget512MiB. Il s'agit d'admission par plan,
pas de RAM totale process ni d'une garantie matérielle.

Compatible par identité/endpoints/tap/délai, rings swap vers plan retiré horsRT ;
DeviceId/program_key/latence pour insert. Seek invalidationO(1), loop conserve,
pause draine PDC/FX. Gain/gate de la révision courante s'applique à la sortie du
ring préparé ; automation signal-time future exige son contrat distinct. Tails
par chemin plus PDC cap10s. La fixture137samples prouve l'alignement logiciel,
les effets internes réels restent à0sample de latence algorithmique.

Supersède la sortie directe et le solo global de la section historique0.8.
Migration1/2/3→4 strictes avec backups exacts ; sources/binary blobs inchangés.
Contrat détaillé M3_ROUTING.md et ADR0007.
