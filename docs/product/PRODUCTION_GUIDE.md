# Effets, sorties et automation dans GenJey Studio 1.0.0

## Mixer plusieurs pistes sur une même tranche

**F8** ouvre **Pistes et effets** sur la console. **F3** affiche la console
compacte sous le montage. Les deux vues partagent la sélection, les niveaux
et les inserts. Le Master à gauche mesure la somme stéréo avant le métronome.
Un clic sur un vumètre efface la crête mémorisée.

1. Gardez une piste par source dans le montage. Réglez les volumes individuels.
2. Cliquez sur **Relier des pistes**. Nommez la nouvelle tranche, par exemple
   « Voix », et cochez la voix principale et les doublages. Pour une tranche
   existante, choisissez son nom dans **Destination**.
3. Cliquez sur **Créer et relier** ou **Appliquer le routage**. Les sorties
   principales changent ensemble. Chaque piste conserve ses clips, ses
   réglages et ses départs auxiliaires. Leurs signaux rejoignent le bus
   avant les inserts communs. La somme rejoint ensuite le Master ou un autre bus.
4. Cliquez sur **FX** sur la tranche commune. Ajoutez par exemple un
   compresseur, puis une réverbération. Cliquez sur un insert pour accéder
   à ses réglages ou utilisez **F5**. Les flèches changent l’ordre du signal.
   **ON** permet de comparer avec le traitement désactivé.
5. Pour ajouter ou retirer des entrées, sélectionnez le bus puis **Entrées…**.
   Les pistes décochées reviennent au Master. Un clic droit sur une source
   donne aussi accès à **Sortie de la piste**. **Ctrl+Z** annule le lot entier.

![Choix des entrées et aperçu du chemin vers la sortie stéréo](../images/relier-pistes.png)

Le bouton de panneau à droite du titre étend la console. La molette fait
défiler les tranches horizontalement. Les flèches gauche et droite changent de
piste depuis son nom. **Organisation** propose la recherche et la hiérarchie des
groupes. Un groupe peut organiser le montage sans recevoir le son de ses membres.
Pour un effet commun, vérifiez toujours leur sortie principale.

Le projet accepte 128 pistes, bus et groupes compris. Le graphe accepte 256
connexions, sorties principales, départs et détecteurs confondus. Chaque
tranche a quatre inserts. Pour prolonger une chaîne, envoyez la première
tranche vers un second bus. Le moteur vérifie l’absence de cycle avant
publication. Les anciennes versions limitées à 64 pistes refuseront les
projets dépassant ce seuil.

### Rejoindre la piste la plus forte

Cliquez sur **Crête** en haut de la console pour faire apparaître la tranche
qui a atteint le plus haut niveau parmi les pistes affichées, même si elle se
trouve hors écran. **Effacer les pics** (ou **RAZ**) efface les crêtes
mémorisées de la console et du Master. Le bouton **Compact** resserre les
tranches. Sur un nom de piste, **Début**, **Fin** et **Page ↑/↓** permettent
de parcourir les grandes sessions.

Cliquez sur le nom d’un effet dans la tranche pour le régler. Le bouton
d’alimentation permet de le contourner. Si la fenêtre est trop basse pour
afficher les quatre boutons, utilisez **ON** dans l’éditeur. Cliquez sur
l’unité du gain pour la passer en dB. Le bouton à droite du panoramique
replace la source au centre.

## Contrôler le master en lecture

**F9** ouvre un moniteur indépendant. Il est également accessible par
**Mesure** sur le Master de **F8**. Lancez le transport avec **Espace**.
Le moniteur prend le signal à la sortie du mixage, avant le métronome
et la comparaison en mono. Il requiert une sortie audio active.

![Mesures du master et maintien des maxima](../images/moniteur-master.png)

| Affichage | Comment le lire |
|---|---|
| 400 ms et 3 s | Sonie momentanée et à court terme en LUFS. Attendez la durée indiquée. Un tiret indique un silence ou une fenêtre de mesure encore incomplète. |
| Crête et crête estimée | Maximum des échantillons en dBFS et estimation inter-échantillons en dBTP avec interpolation ×4. Une crête proche de zéro appelle un contrôle du gain. |
| Spectre | La courbe turquoise montre le signal mesuré. L’ambre conserve le maximum observé par bande. Survolez une fréquence pour afficher les deux valeurs. |
| Corrélation | Sur 400 ms, +1 correspond à des canaux proportionnels en phase. Les valeurs négatives peuvent indiquer une annulation en mono. |
| Écart mono | Variation de puissance quand on remplace chaque canal par la moyenne gauche/droite. Une annulation totale atteint le plancher d’affichage de −90 dB. |

Les deux fenêtres de sonie suivent les durées définies dans [EBU Tech 3341, § 2.2](https://tech.ebu.ch/docs/tech/tech3341.pdf).
Pour connaître la sonie intégrée du titre entier, utilisez l’analyse **F7**.
Les crêtes inter-échantillons restent des estimations.

**Figer la vue** conserve le relevé visible pendant que les mesures continuent.
**Remise à zéro** lance une nouvelle mesure. Une nouvelle lecture ou un
changement de plan audio commence également une nouvelle série. Si l’affichage
prend trop de retard, le moniteur repart sur des trames contiguës.

**Écouter en mono** permet de comparer un passage. Le basculement progressif
concerne uniquement l’écoute. L’arrêt, la réduction ou la fermeture du moniteur
rétablit la stéréo. L’écoute et les mesures laissent le mix, l’historique
d’édition et le fichier WAV intacts.

## Régler un effet pendant la lecture

Dans l’arrangement ou la console **F3**, cliquez sur **+ FX** ou **FX**.
La fenêtre indique la piste cible et ses quatre emplacements, de gauche à droite.
Le traitement s’applique à tous les clips de cette piste. Pour traiter un
seul extrait, utilisez **Isoler + FX** dans l’éditeur audio. Le bouton **⋮**
permet de déplacer ou retirer l’insert. Si des courbes ou un routage de
sidechain sont concernés, vérifiez l’avertissement avant de valider.

![Quatre emplacements de la piste Test A avec le gain de l’EQ et les commandes de bypass](../images/inserts-rapides.png)

Cliquez sur le nom d’un effet dans cette fenêtre ou l’inspecteur, sur **Éditeur** dans
**Pistes et effets** ou sur le nom de l’insert actif dans la console. **F5**
ouvre aussi l’éditeur de la piste sélectionnée. S’il n’y a aucun insert,
choisissez le premier effet. Les onglets numérotés suivent l’ordre du signal.
**+ Effet** ajoute un traitement à la fin, **Gérer…** ouvre le routage
et les commandes de déplacement et de suppression.

Déplacez la fenêtre par sa barre de titre. Un double-clic sur la barre
la recentre. La lecture reste commandée par **Espace** hors saisie.
Les vumètres indiquent le niveau audio. L’EQ et le compresseur proposent aussi des mesures directement dans le graphique.

| Pour… | Geste |
|---|---|
| Modifier une valeur | Glissez le potentiomètre vers le haut ou le bas, ou utilisez la molette. Maintenez **Maj** pour affiner. |
| Saisir une valeur | Cliquez sur le nombre ou appuyez sur **Entrée** depuis le potentiomètre. Une virgule décimale est acceptée. Validez avec **Entrée**. |
| Utiliser le clavier | **Tab** change de contrôle. Les flèches règlent la valeur, **Page précédente/suivante** accélère le déplacement. |
| Revenir au réglage initial du constructeur | Double-cliquez sur un potentiomètre ou appuyez sur **Début**. **Réinitialiser** rétablit tout le programme. |
| Annuler | **Échap** abandonne le geste ou ferme l’éditeur au repos. **Ctrl+Z** annule un réglage validé. |
| Comparer | **Actif** contourne l’effet. Cliquez sur **Bypass** pour le réactiver. Le premier réglage place la nouvelle version en **B** et conserve l’original en **A**. |

Chaque insert conserve sa comparaison A/B tant que la fenêtre reste ouverte.
Les deux versions sont modifiables. Changer de version applique son programme.
Le projet conserve la version active. Pour archiver un réglage, mémorisez la
chaîne dans **F6**.

Pendant la lecture, déplacez le fader ou le panoramique de la console, ou
le réglage principal d’un effet actif. **Écoute en attente** devient **Écoute
en direct** après confirmation du moteur. Le filtre utilise sa fréquence de
coupure et le compresseur son seuil. L’EQ permet d’écouter le déplacement
de chaque point et le réglage du Q, y compris sur une nouvelle bande.
Les huit autres effets utilisent le mix. Les autres paramètres prennent
effet au relâchement.

Un geste validé ajoute une seule opération à l’historique. **Échap** permet
de l’abandonner. Une écoute transitoire ne crée aucune courbe et ne passe
pas dans l’export. En mode **Read**, la courbe active garde la priorité pour
le paramètre qu’elle pilote. Pendant une passe d’écriture, utilisez les
commandes d’automation de la console.

![Potentiomètres de Space et comparaison des réglages](../images/space.png)

<a id="travailler-sur-la-courbe-de-legaliseur"></a>

## Travailler sur la courbe de l’égaliseur

Ouvrez **F5 → EQ paramétrique** ou sélectionnez cet insert dans **F8**.
Un premier point existe déjà. **Cliquez dans une zone libre du graphique**
pour ajouter les suivants, jusqu’à sept bandes dans le même insert.

![Égaliseur et spectre d’entrée pendant la lecture](../images/eq-spectre.png)

- Glissez un point vers la gauche ou la droite pour déplacer sa fréquence,
  vers le haut ou le bas pour modifier son gain. **Maj** affine le geste.
  La molette règle le Q. Sur une cloche, un Q élevé resserre la correction.
- Cliquez sur un numéro pour retrouver une bande masquée par une autre.
  Le numéro reste attaché à son point lorsque deux fréquences se croisent.
  Un emplacement vide ajoute un point à gain nul.
- Faites un clic droit sur un point ou utilisez la liste sous le graphique.
  **Cloche** corrige une zone. **Plateau grave** et **Plateau aigu** corrigent
  tout un côté. **Coupe-bas**, **Coupe-haut** et **Réjecteur** atténuent
  respectivement le grave, l’aigu ou une fréquence précise. Leur gain est fixe.
- Saisissez les valeurs sous le graphique et validez par **Entrée**.
  Sur la courbe, **1 à 7** sélectionnent ou créent une bande, les flèches
  modifient fréquence et gain, **Page précédente/suivante** règle le Q.
  **ON/OFF** désactive une bande. **Suppr** efface seulement le point.
- Le fond bleu représente le **spectre d’entrée** stéréo sur 4 096 trames,
  après les traitements précédents. Son échelle va de −90 à 0 dBFS.
  La courbe **Total** représente la somme des corrections en dB. Elle reste
  disponible à l’arrêt. À fréquence d’échantillonnage basse, le moteur
  limite la fréquence de calcul à 45 % de cette fréquence.
- L’automation de gain garde la **bande 1**. La retirer, la désactiver ou
  choisir un filtre à gain fixe suspend sa correction. La courbe reste
  associée au même emplacement. En mode Read actif sur ce gain, terminez
  le geste pour écouter la modification.

Les gestes de manipulation directe s’inspirent du
[manuel de Fruity Parametric EQ 2](https://www.image-line.com/fl-studio-learning/fl-studio-online-manual/html/plugins/Fruity%20Parametric%20EQ%202.htm).
Les filtres suivent les équations de l’[Audio EQ Cookbook du W3C](https://www.w3.org/TR/audio-eq-cookbook/).

## Régler le compresseur à l’oreille

![Seuil, ratio et réduction mesurée sur le détecteur externe](../images/compresseur.png)

1. Dans **F5 → Compresseur**, glissez le point turquoise horizontalement
   pour régler le **seuil**, puis la poignée orange verticalement pour régler
   le **ratio**. Le seuil s’écoute pendant le geste. Le ratio prend effet au
   relâchement. Les flèches et **Maj** permettent les petits ajustements.
2. Cliquez ailleurs dans le graphique pour tester un niveau d’entrée stable.
   Le point d’essai affiche la sortie théorique avec le gain et le mix
   actuels. Cette simulation suppose un détecteur au même niveau que le
   signal traité. Déplacer la sonde laisse le projet intact.
3. Lancez la lecture pour observer **Réduction en direct**. Cette valeur
   affiche le maximum de réduction appliqué par le compresseur sur la
   période mesurée, avant compensation et mix parallèle. Le détecteur suit
   l’attaque et le relâchement. À l’arrêt, **Réduction simulée** correspond
   au niveau d’essai.
4. Adaptez **Attaque** pour préserver le début des frappes. Les boutons
   **1/16**, **1/8** et **1/4** calculent un relâchement en millisecondes
   au tempo actuel. La durée reste fixe si le tempo change ensuite.
5. **Gain →** propose une compensation au niveau d’essai, plafonnée à
   +6 dB en un clic. Le réglage manuel va jusqu’à +24 dB. Écoutez en A/B
   et surveillez le niveau du master. Une piste externe peut déclencher une
   réduction très différente de celle prévue par la simulation.
6. Pour le *ducking*, insérez le compresseur sur la basse, choisissez
   **Ducking**, puis la grosse caisse dans **Détecteur**. **Pré-fader** prend
   le signal avant le niveau de la grosse caisse. **Post-fader** le suit.
   Dans **F8**, réglez le gain du détecteur et validez par **Relier**.
   **Entrée de cet insert** revient à la détection interne.

## Caler les répétitions

Choisissez **Delay stéréo** ou **Delay ping-pong**. À 120 BPM, **1/8** donne
250 ms, **1/8 ·** donne une croche pointée de 375 ms et **1/8 T** un triolet
de croches de 167 ms. Les divisions qui dépassent 1 000 ms sont désactivées.
**Tap** mesure l’intervalle entre deux clics et moyenne jusqu’aux quatre
derniers intervalles. Les valeurs sont inscrites en millisecondes et restent
fixes si le tempo change.

![Réglage d’un écho ping-pong à la croche pointée](../images/ping-pong.png)

**Vers Ping-pong** conserve le temps, la répétition et le mix. Démarrez
avec **Rebond** sur une voix mono, puis augmentez **Écart stéréo** pour
entendre l’alternance. **Absorption** assombrit les échos suivants. Pour
revenir au delay classique, réduisez d’abord la répétition à 75 % ou moins.

## Donner du mouvement

- **Chorus stéréo** superpose deux voix modulées. Essayez **Doublage** sur un
  instrument seul ou **Nappe** pour élargir le son.
- **Phaser 6 étages** balaie le spectre. **Planant** donne un cycle lent.
  **Inverse** utilise un retour négatif pour changer la couleur du balayage.

![Phaser et quatre inserts sur un écran compact](../images/phaser.png)

## Réutiliser une chaîne d’effets

Sélectionnez la piste ou un de ses clips, puis ouvrez **Chaînes…** avec **F6**.
Le volet de droite affiche les traitements dans leur ordre d’application.
Neuf chaînes sont disponibles. **Écho et espace** associe les deux effets
classiques. **Voix large**, **Rebonds stéréo** et **Mouvement analogique**
utilisent les nouveaux traitements.
Choisissez la division du delay. Studio convertit cette durée en millisecondes
au tempo actuel. Le délai reste ensuite fixe, même si vous changez le tempo.
Lorsque la durée dépasse une seconde, choisissez une division plus courte.

![Bibliothèque de chaînes et division du delay](../images/chaines.png)

**Ajouter à la piste** ajoute les inserts après les effets existants. Une piste
peut en avoir quatre. L’ajout reste désactivé si la chaîne entière ne tient pas.
**Bypass tout** désactive les inserts actifs. **Activer tout** les réactive tous.
**Ctrl+Z** restaure l’état antérieur, y compris les bypass individuels.

Pour recopier des réglages, nommez la chaîne de la piste active puis cliquez sur
**Mémoriser la chaîne**. Sur l’autre piste, ouvrez **F6 → Mes chaînes**. La copie
conserve les programmes et leurs états de bypass. Elle utilise de nouvelles
identités, sans courbes d’automation ni liaisons sidechain. Vous pouvez conserver
16 chaînes dans les préférences locales. **Oublier** retire un préréglage et
laisse les inserts déjà posés dans vos projets. GenJey Studio reprend les banques
des anciennes éditions de développement. Les changements sont enregistrés
séparément pour préserver les réglages des installations précédentes.

Le format 15 conserve l’EQ multibande. Une ancienne cloche unique active
garde son format jusqu’à l’ajout d’un point, une désactivation de bande ou
un changement de forme. **Reverb 2** demande au minimum le schéma 14,
même en bypass ou sur une piste gelée. Space, Ping-pong, Chorus et Phaser
demandent au minimum le schéma 13. Les traitements classiques restent
au format 12. Conservez une copie avant d’essayer un nouvel effet si vous
devez revenir à une version antérieure. Le journal de récupération peut
contenir cet effet même après une annulation.

## Doser la réverbération

1. Dans l’inspecteur, cliquez sur **+ Reverb 2**, puis sur le nom de l’insert.
   Avec une réverbération classique ou Space déjà présente, cliquez sur
   **Reverb 2 · 12 s**. La conversion conserve l’insert, les réglages communs,
   le bypass et la courbe de mix. **Ctrl+Z** restaure le traitement précédent.
2. Essayez **Cathédrale** pour une traîne de 12 s ou **Immense** pour 20 s.
   Les boutons **2 s**, **6 s**, **12 s** et **20 s** changent uniquement la
   durée. Pour saisir par exemple 8,25 s, cliquez sous le bouton **Durée**,
   tapez `8,25` et appuyez sur **Entrée**.
3. **Durée** règle le temps nécessaire pour perdre 60 dB, appelé RT60.
   La réverbération baisse progressivement et peut être masquée par les
   autres pistes avant ce délai. **Taille** espace les réflexions. Pour
   garder une longue traîne dans une petite pièce, réduisez seulement la taille.
4. Si le son disparaît trop vite, écoutez la piste en solo et vérifiez le
   bypass, le mix et sa courbe d’automation. Remontez **Résonance** et réduisez
   **Absorption**. Sur un insert, commencez avec un mix traité de 30 à 45 %.
   Surveillez le niveau du master en augmentant les niveaux.

![Reverb 2, préréglage Immense et réglage de la durée](../images/reverb2.png)

### Salle

**Pré-délai** retarde uniquement la réverbération, de 0 à 500 ms. Essayez
30 à 60 ms pour détacher une voix. Les raccourcis **1/64** à **1/8** utilisent
le tempo courant et enregistrent une durée fixe arrondie à la milliseconde.
**Diffusion** rend le champ plus dense. **Réflexions** dose les premiers
rebonds et **Résonance** la traîne. Les deux vont jusqu’à 200 %. Avec la
résonance à zéro, vous entendrez uniquement les premières réflexions dans le
signal traité. **Mix traité** règle le mélange avec le son direct.

### Couleur

**Coupe-bas** retire les graves à l’entrée de la salle. À 20 Hz, ce filtre
est désactivé. **Coupe-haut** adoucit l’entrée et se désactive à 20 000 Hz.
**Absorption**, dans l’onglet Salle, accélère la décroissance des aigus.
**Durée grave** multiplie la durée par 0,25 à 2 sous la fréquence de
**Transition**. Avec 20 s et 2 ×, les fréquences les plus basses peuvent
résonner environ 40 s. Essayez 0,65 × pour laisser de la place à la basse.

**Modulation** et **Vitesse** font varier les temps de propagation. Un faible
dosage donne du mouvement aux sons tenus. Ramenez la modulation à zéro pour
une hauteur stable. **Largeur** passe du mono à la pleine stéréo.
Le graphique schématise les pentes de décroissance en décibels. La ligne
violette représente la durée principale, la bleue les graves et la grise
l’absorption des aigus.

![Reverb 2, durée du grave doublée dans l’onglet Couleur](../images/reverb2-tone.png)

### Écoute, retour et export

Laissez la lecture dépasser le dernier clip. Changer la durée pendant une
résonance préserve les échos en cours. Un changement de taille ou de
pré-délai reconstruit la salle. Rejouez le clip pour entendre la nouvelle
attaque. Le bouton **Pause** laisse décroître le son. **Espace** arrête la
lecture et revient au point de départ. Ce repositionnement efface la mémoire
des effets, comme **Stop**.

Pour conserver tout le signal direct, placez l’insert actif en dernier et
cliquez sur **Retour dédié…**, puis **Créer le retour**. Dans **F3**, réglez
le fader du bus **Retour réverbération**. Le départ post-fader est à gain
unitaire et le retour, à 100 % d’effet, rejoint la même sortie que la piste.
Les préréglages conservent ce mix sur un bus déjà réglé à 100 %. **Ctrl+Z**
annule le transfert. Une piste gelée, une courbe d’automation sur l’effet, un
départ existant ou une piste alimentant un détecteur demandent de revoir le
routage avant la conversion.

Dans **Exporter → Résonance finale**, choisissez **Naturelle** pour inclure
la décroissance au-delà du dernier clip. GenJey réserve une marge pour
laisser le son s’éteindre. Une durée de 20 s peut donc ajouter environ 25 s
au WAV. Avec Reverb 2, le mix peut se prolonger de 60 s au total, y compris
les effets en série et sur les bus. Les chaînes classiques seules gardent
leurs limites de 8 s par effet et de 10 s au total. **Durée fixe** impose
0 à 60 s. À zéro, le fichier s’arrête à la fin musicale. Pour une plage
précise, incluez le temps de résonance à conserver.

## Automatiser une piste, un clip ou un effet

Dans **Automation**, le premier menu fixe la cible de la courbe. Pour une
piste, choisissez Gain ou Panoramique. Le même choix existe pour un clip audio.
Un insert expose sa coupure, son gain d’EQ, son seuil ou son dosage selon le
traitement. Les points sont en noires depuis le début du projet, ou depuis le
début du clip pour une courbe locale. Une coupe conserve les ancres de source.
Un bord rogné masque les points extérieurs, ils réapparaissent en l’étendant.

Choisissez interpolation linéaire ou par paliers. **Liste clavier** donne accès
aux flèches, Début, Fin et aux pages. Entrée passe en saisie. Ctrl+↑ ou Ctrl+↓
passe au voisin. Une autre édition du projet invalide le brouillon. Utilisez
**Recharger** pour repartir de la courbe du projet.

Read remplace la base du paramètre. Le geste manuel est prioritaire pour sa
cible. Le gain et le panoramique du clip sont appliqués à la source, les inserts
traitent la somme, puis le fader règle la sortie. Un départ pré-fader conserve
le signal après effets. Les courbes de piste et d’insert suivent le temps du projet.

### Enregistrer un geste

Dans **Automation**, sélectionnez le paramètre, la piste et un mode de saisie.
Cliquez sur **Lecture** puis déplacez le curseur. Les flèches gauche et droite
permettent aussi un réglage fin.

| Mode | Partie écrite |
|---|---|
| Touch | Seulement pendant la manipulation, puis retour à la courbe précédente |
| Latch | Depuis le premier geste, maintien de la dernière valeur jusqu’à la fin de la passe |
| Write | Toute la plage parcourue, y compris avant le premier mouvement du curseur |

Avec un moteur actif, chaque geste accepté est entendu en lecture. Le moteur
renvoie sa position de transport. **Terminer** conserve les points reçus dans
le brouillon. **Abandonner** le restaure. **Appliquer** publie une seule édition
annulable. Évitez les retours en arrière et les boucles pendant cette passe.
Une discontinuité annule la saisie en préservant le brouillon précédent. Limite de
4 096 points par courbe. En mode sans périphérique, la répétition utilise le
curseur de l’interface et ne permet aucune écoute.

**Réduire** dégage la console pendant la passe. L’apprentissage associe un CC
reçu à la cible courante. Avec Touch, l’absence de mouvement pendant 250 ms
relâche un contrôleur continu. Le mode en direct pour un clip nécessite un
placement d’arrangement. Les clips du lanceur restent modifiables numériquement.

## Contrôleurs et prise MIDI

Dans le piano, éditez un changement de contrôle en indiquant sa position, le
canal, le numéro et la valeur de 0 à 127. La pédale CC64 soutient les notes
à partir de 64. Les copies liées partagent notes et contrôleurs.
L’import SMF strict accepte les CC. Le mode limité aux notes les écarte.

Dans la fenêtre MIDI, recherchez les ports puis choisissez explicitement
la source d’entrée, le canal ou tous les canaux, et l’instrument. Pour piloter
un instrument externe, choisissez une destination et son canal de sortie.
Une seule destination est active à la fois. Seuls les événements séquencés
l’alimentent. La panique coupe le routage. Le matériel externe ne figure
pas dans l’export hors ligne.

Pour plusieurs passes, réglez la boucle du transport avant d’armer. Réglez
le décompte et éventuellement les bornes de punch en noires. Arrêtez la prise,
comparez les passes puis validez celle à incorporer au projet. Conservez le
dossier du journal si la session est interrompue.

## Variantes musicales liées

Dans le menu contextuel d’un clip de notes, **Dupliquer en liant les notes** crée
une instance distincte partageant le même pattern. Son déplacement, sa longueur,
son gain et son nom restent locaux. Le piano indique **Lié · N** et les identités
des clips concernés ; modifier une note affecte toutes ces instances.
**Rendre les notes indépendantes** détache seulement l’instance ciblée avec des
identités neuves. La copie ordinaire reste indépendante par défaut. Annuler/rétablir
et sauvegarder/réouvrir conservent ces choix. Le partage de fichier audio immuable
ne signifie pas que les propriétés des clips audio sont liées.

## Mastering automatique

Mettez l’arrangement en pause et appuyez sur
**F7**. L’analyse démarre à la première ouverture. Elle couvre l’arrangement
complet, y compris les courbes d’automation, les solos, les groupes, les
départs et les résonances naturelles. Enregistrez les lancements de scènes
à conserver dans l’arrangement avant cette étape.

![Comparaison A/B avec forme d’onde, boucle de préécoute, niveaux et traitements](../images/mastering.png)

1. Commencez avec **Équilibré** (−14 LUFS) et un plafond de −1 dBTP.
   **Naturel** (−16 LUFS) privilégie les contrastes. **Dense** (−11 LUFS)
   admet davantage de réduction de crête. Ces valeurs sont des points de
   départ. Ajustez la cible et le plafond selon la destination du WAV.
2. Choisissez la fréquence du WAV puis relancez l’analyse si un réglage
   a changé. **Master** compare le niveau intégré, la crête estimée, le
   facteur de crête, la corrélation gauche/droite et neuf bandes de fréquences.
   Pour une même bande, comparez les deux couleurs. Les barres indiquent la
   répartition de l’énergie dans chaque version, indépendamment du gain global.
3. **Pistes** mesure le signal après les inserts, avant le fader. Recherchez
   une piste ou un effet pour lire son spectre, ses crêtes, les réglages de
   base des inserts et le nombre de courbes. En sidechain, le nom de la
   piste de commande et la crête reçue par le détecteur apparaissent sous
   le compresseur. Les courbes s’appliquent pendant le rendu. **Samples** montre les sources brutes, les prises retenues, les
   pistes gelées et les samples d’instruments déclenchés. Les portions audio
   qui se recouvrent dans un même fichier sont mesurées une seule fois.
   Les répétitions s’entendent intégralement dans le mix.
4. Cliquez dans la forme d’onde, puis appuyez sur **Espace**. Pendant la
   lecture, cliquez ailleurs pour écouter immédiatement un autre passage.
   Avec **A** et **B**, passez du mix d’origine au master au même instant.
   **Volume comparable** atténue la version la plus forte en fonction du RMS
   du morceau entier. Décochez cette case pour juger le gain du master.
5. Avec **Parcourir…**, choisissez un nouveau fichier, puis **Exporter le master**.
   Le WAV stéréo est disponible en PCM 16 ou 24 bits avec dither facultatif
   ou en flottant 32 bits. Le programme contrôle la correspondance avec le
   rendu analysé avant de publier le fichier. Une modification du projet
   impose une nouvelle analyse. **Ctrl+E** conserve l’export classique du mix.

### Écouter un passage précis

Le lecteur de **F7** suit sa propre position. Son point de départ initial
est celui de l’arrangement. Les déplacements dans cette fenêtre conservent
l’analyse, la position du projet et le contenu du WAV. **Espace** démarre
la lecture ou l’arrête en revenant au dernier point choisi. Sans boucle,
le lecteur poursuit jusqu’à la fin des résonances. Si vous modifiez le profil
ou la fréquence et relancez l’analyse du même arrangement, le lecteur retrouve
votre passage.

| Geste | Résultat |
|---|---|
| Clic dans la forme d’onde | Place le départ, y compris en cours de lecture. Un clic hors de la boucle la désactive. |
| Clic dans le temps affiché puis **Entrée** | Accède par exemple à `1:30,250` ou à `90,25` secondes. |
| Glisser sur la forme d’onde | Répète le passage sélectionné. Faites glisser les poignées ambrées pour ajuster ses limites. La durée minimale est de 100 ms. |
| **L** ou **Boucle** | Active ou désactive la répétition de la dernière sélection, ou du morceau entier si aucune zone n’a été tracée. |
| **A** ou **B** | Écoute le mix violet ou le master vert à la même position. |
| **←** et **→** sur la forme d’onde | Décalent de cinq secondes, ou d’une seconde avec **Maj**. **Début** revient à zéro, **Fin** rejoint la dernière seconde. |
| **I** puis **O** sur la forme d’onde | Fixent les bornes d’entrée et de sortie de la boucle. |

Le lecteur utilise PipeWire. Il réutilise les deux signaux calculés pendant
l’analyse, à la fréquence du WAV et avant quantification et dither. Au-delà
de 16 Mio, il réserve un fichier temporaire privé dans le dossier temporaire
du système. À 48 kHz, comptez environ 44 Mio par minute. La fermeture de la
fenêtre conserve l’analyse pour pouvoir la rouvrir. Une nouvelle analyse,
une modification du projet, un changement de session ou la fermeture du
logiciel libèrent le cache. Si l’espace manque, le rapport et l’export WAV
restent disponibles.

### Comment le traitement est choisi

L’analyse s’effectue localement et conserve ses réglages le temps de la
session. Le moteur tient compte de la densité des sources, des pistes qui
concentrent le grave et des compresseurs déjà en service. Des règles bornées
adaptent le coupe-bas, trois bandes d’égalisation, la largeur stéréo, la
compression, le gain et un limiteur stéréo à anticipation. La seconde passe
mesure le signal traité et ajuste le niveau final. Le plafond de crête et
la préservation des attaques ont priorité sur la cible LUFS.

La mesure stéréo utilise la pondération K et les seuils de la
[recommandation UIT-R BS.1770-5](https://www.itu.int/dms_pubrec/itu-r/rec/bs/R-REC-BS.1770-5-202311-I%21%21PDF-E.pdf)
sur des fenêtres de 400 ms espacées de 100 ms. Le
[guide EBU Tech 3341](https://tech.ebu.ch/docs/tech/tech3341.pdf) décrit la
mesure intégrée. La crête entre échantillons est estimée par suréchantillonnage
×4 avant encodage. Ces mesures internes ne sont pas certifiées. Un mix trop
court, silencieux ou sous le seuil de mesure doit être corrigé avant l’export.

Seule la sortie stéréo du master reçoit ces traitements. Les inserts, les
faders et les médias du projet restent intacts. En cas de saturation à la
source ou de grave qui disparaît en mono, vérifiez les pistes concernées
dans **F8** et réécoutez la version corrigée avant diffusion.

## Exporter un mix

Cliquez sur **Exporter**, choisissez **Fichier → Exporter en WAV…** ou appuyez
sur **Ctrl+E**. Choisissez un profil, puis ajustez ses réglages si nécessaire.

| Profil | Fréquence | Résolution | Dither TPDF | Usage |
|---|---|---|---|---|
| Studio | 48 kHz | PCM 24 bits | Désactivé | Réglage initial pour un mix stéréo |
| CD audio | 44,1 kHz | PCM 16 bits | Activé | Livraison en 16 bits |
| Haute résolution | 96 kHz | PCM 24 bits | Désactivé | Livraison à 96 kHz |
| Réf. d’écoute | Fréquence du moteur | Flottant 32 bits | Désactivé | Comparaison ou reprise dans un autre logiciel |

![Options WAV et estimation du poids du fichier](../images/export-wav.png)

**Vérifier un raccord.** Mettez la lecture en pause et placez le curseur sur la
coupe avant d’ouvrir **Ctrl+E**. Cliquez sur **Écouter au curseur**, même sans
nom de fichier. La préécoute rejoue en boucle jusqu’à huit secondes dans la plage
choisie. Elle commence en général deux secondes avant le curseur et se recale
aux limites de la plage. Elle s’arrête à la fermeture de la fenêtre, à la demande
ou après cinq minutes d’écoute. Elle utilise `pw-play` et nécessite PipeWire.

Un saut en lecture réinitialise les effets. La préécoute et l’export calculent
tout ce qui précède le point d’écoute. Une réverbération lancée par une coupe
antérieure reste donc audible. Sur un long montage, cette préparation peut
prendre quelques secondes. La préécoute restitue le signal à la fréquence du WAV,
avant plafond de crête, quantification et dither. Elle ne crée aucun fichier WAV.

**Comparer avec la lecture.** Le profil **Réf. d’écoute** sélectionne le flottant
32 bits à la fréquence du moteur et décoche le plafond de crête. Choisissez
**Naturelle** pour la fin du morceau. Comparez au même niveau, depuis le début
de l’arrangement, avec les mêmes courbes validées et sans boucle. Le lanceur,
le métronome et les entrées écoutées en direct peuvent modifier le son entendu.
La fenêtre signale notamment un lanceur actif ou un décalage entre la révision
en cours d’écoute et celle à exporter.

**Choisir la fréquence.** L’application fige la fréquence du moteur au lancement
du rendu et utilise 48 kHz en l’absence de périphérique. Les positions des clips,
fondus, automations, délais et réverbérations restent sur cette grille. Lorsque le
WAV demande une autre fréquence, un filtre de conversion à phase linéaire traite
le signal après le mixage, par blocs, sans fichier intermédiaire. Sa compensation
temporelle conserve le départ de l’arrangement. Le plafond de crête éventuel
est calculé après cette conversion.

Les fréquences proposées sont 44,1, 48, 88,2, 96, 176,4 et 192 kHz ainsi que
celle du moteur si elle diffère. Choisissez
celle demandée pour la livraison. Passer de 48 à 96 kHz double le volume de
données à durée et résolution identiques. Une fréquence plus élevée ne restitue
pas les détails perdus à l’enregistrement.

Le PCM écrête les niveaux au-dessus de 0 dBFS. Le flottant les conserve.
Le rendu n’applique aucune normalisation automatique. Le dither TPDF ajoute
un bruit de très faible niveau pour limiter la distorsion de quantification.
Réservez-le à la conversion finale en PCM, en particulier en 16 bits. Il est
désactivé en flottant. La qualité choisie reste disponible au prochain lancement.

**Plafonner la crête à −1 dBFS** est facultatif. La première passe mesure la
plus forte crête d’échantillon sur les deux canaux du WAV demandé, résonance
incluse. La seconde réduit le gain de manière uniforme uniquement si le seuil
est dépassé. La réduction précède la quantification et le dither. Aucune
compression ni amplification des passages faibles. Le résultat indique le
niveau de crête et, le cas échéant, la réduction appliquée. Cette mesure ne
calcule ni la crête interéchantillon ni le niveau sonore intégré en LUFS.

L’option est désactivée à chaque ouverture et indisponible sur les pistes
séparées pour préserver leur équilibre. Les deux passes consomment davantage
de temps de calcul. Elles partagent un seul fichier de sortie temporaire.

Pour extraire une partie du mix, cochez **Plage précise** et renseignez le début
et la fin en temps depuis zéro. La fin est exclue. **Boucle** reprend les bornes
de la boucle si elles sont disponibles. Le moteur calcule la partie précédente
afin de préserver les notes et les résonances déjà engagées. Cette préparation
compte dans la progression. Pour le mix complet, choisissez une résonance
naturelle ou une durée de 0 à 60 secondes après le dernier clip.

Vérifiez la durée et le poids estimés. La résonance naturelle est calculée lors
de la préparation du rendu. Chaque WAV doit tenir dans la limite RIFF de 4 Gio.
**Parcourir…** permet de choisir un nouveau fichier. Cliquez sur **Exporter le WAV**.
Le rendu utilise une instance indépendante du moteur. Il porte sur l’arrangement,
effets et automation inclus. Le métronome d’écoute et les clips joués uniquement
dans le lanceur sont exclus.

Pour rendre le mix complet en un clic, ouvrez la flèche à droite
d’**Exporter** puis **Export rapide**. Ce chemin conserve le PCM 16 bits à
48 kHz sans dither et la résonance naturelle.

## Livrer les pistes séparées

Dans **Exporter**, cochez **Pistes séparées**. Le dialogue indique
le nombre de WAV et leur poids estimé. Choisissez un dossier neuf dont le parent
existe. Studio vérifie la place nécessaire pour l’ensemble avant d’écrire, puis
publie le dossier sans écraser un dossier existant. Un système de fichiers
compatible avec `RENAME_NOREPLACE` est nécessaire.

Les WAV stéréo float32 sans dither sont alignés et de même durée. Une sortie
principale active vers le master fournit un fichier. Une piste routée uniquement
vers un groupe se trouve dans le fichier de ce groupe. Un retour auxiliaire
commun a son propre fichier quand il rejoint directement le master. Les effets,
détecteurs, solos, compensations de latence et automations agissent comme dans
le mix complet. Une sortie active peut rester silencieuse sur la plage choisie.
Le fichier `stems.json` fournit l’ordre, les identités et les noms.

Pour vérifier la somme, importer tous les WAV au même départ à gain unitaire,
sans traitement supplémentaire. Utiliser comme référence le mix **float32**
de la même révision, avec fréquences de mix et de sortie, plage et résonance
identiques. Le fichier `stems.json` indique ces fréquences dans `mix_rate` et
`sample_rate`. La conversion séparée des pistes peut produire de très faibles
écarts d’arrondi lors de leur addition en flottant.

## Déplacer le projet

**Exporter ▾ → Préparer une copie autonome…** : choisir un parent existant puis
un nom de dossier nouveau. Tous les médias de la révision figée sont copiés par
chunks, SHA256 et dimensions vérifiés ; le manifeste est publié après fsync.
Aucun dossier existant, même vide, n’est remplacé. Média absent/corrompu : erreur
explicite, aucune réussite incomplète. Annuler nettoie seulement les fichiers
créés par cette opération. L’original reste ouvert et inchangé.
Les caches et l’ancien journal ne sont pas copiés. Les devices actuels sont
internes : aucun binaire tiers n’est inclus. Le dossier peut être visible pendant
le travail, sans manifeste avant la publication. Parent Linux sans symlinks ;
la copie doit être hors du projet source.

## CLI sans Qt

Pour reproduire le rendu de l’application, donnez à `--mix-rate` la fréquence du moteur affichée dans **Ctrl+E**. Sans cette option, la CLI calcule le mix à la fréquence du WAV demandée.

```sh
. scripts/env.sh
cargo run --locked -p studio-render -- automation-demo demo-generated/automation
cargo run --locked -p studio-render -- export PROJET mix24.wav 48000 --format pcm24 --dither tpdf
cargo run --locked -p studio-render -- export PROJET mix-cd.wav 44100 --mix-rate 48000 --format pcm16 --dither tpdf
cargo run --locked -p studio-render -- export PROJET extrait.wav 48000 --format float32 --start-beat 4 --end-beat 8
cargo run --locked -p studio-render -- export PROJET fin.wav 48000 --tail 2
cargo run --locked -p studio-render -- portable PROJET NOUVEAU_DOSSIER
```

La CLI récupère la dernière révision journalisée disponible. Les sorties exigent
des noms nouveaux. Sauvegarder dans l’application reste la confirmation visible
de sa durabilité. Le schéma 12 migre les versions 1 à 11 à la lecture et conserve les originaux
exacts avant la première écriture ; un ancien binaire refuse ce nouveau schéma.
