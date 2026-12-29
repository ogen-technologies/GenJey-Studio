# Monter deux morceaux dans GenJey Studio 1.0.0

[Installer sur Ubuntu](../../README.md#installer-sur-ubuntu) · [Épingler au dock](../../README.md#lancer-et-épingler-au-dock) · [Créer un raccourci sur le bureau](../../README.md#ajouter-un-raccourci-sur-le-bureau)

Fermez toute autre instance qui utilise le même projet. Appuyez sur **Super**,
recherchez **GenJey Studio** et ouvrez-le, ou lancez `genjey-studio` dans un terminal.
**Ctrl+O** ouvre un projet existant. Pour travailler dans un autre dossier,
lancez `genjey-studio "$HOME/MonPremierMix"`.

Pour travailler depuis les sources, consultez le [guide de compilation](../../BUILDING.md).
Avec le paquet dans `dist/`, la commande `./scripts/run-local.sh` ouvre
`projects/mon-premier-son` dans le dépôt. Utilisez **Ctrl+O** si vous souhaitez
retrouver ce projet après l’installation système.

Pour afficher la version et la licence, cliquez sur le logo en haut à gauche
ou choisissez **Aide → À propos de GenJey Studio**.

**Retrouver un projet.** Ouvrez **Fichier → Projets favoris** avec **Ctrl+Maj+O**.
Ajoutez le projet actif après sa première sauvegarde. Chaque favori mémorise un
nom et un chemin sur cet ordinateur, dans une liste de 16 entrées. Le bouton
**Retirer** supprime uniquement le raccourci. Avec **Ctrl+O**, choisissez le dossier
qui contient `project.json`. Si vous avez des modifications, **Ouvrir sans sauvegarder**
laisse le journal en place. Une modification inscrite au journal peut donc réapparaître
lors d’une récupération. Fermez la session avant de déplacer son dossier.

**Naviguer sans interrompre la lecture.** Cliquez dans la miniature sous les pistes
pour centrer la vue. Glissez la fenêtre de la miniature pour parcourir le morceau.
**Échap** annule le glissement. **Ctrl+molette** zoome autour du point visé.
Le bouton de recentrage à gauche de la miniature retrouve la tête de lecture.
**Cadrer** montre la sélection et sa durée. Les flèches sous les pistes
parcourent les 24 derniers cadrages, indépendamment de **Ctrl+Z**.
**Ctrl+F** recherche par nom, piste ou effet, sans tenir compte des accents.
Essayez deux mots comme `reverb batterie`. Vous pouvez filtrer et trier les
résultats avant de valider avec **Entrée**.

## De deux fichiers à un mix

1. Appuyez sur **Ctrl+N**, donnez un nom au nouveau mix et choisissez son dossier parent.
   Si le projet ouvert a changé, choisissez **Créer sans sauvegarder**, **Sauvegarder et créer**
   ou **Annuler**. Dans le premier cas, la dernière sauvegarde reste intacte. À la réouverture
   avec **Ctrl+O**, GenJey Studio peut récupérer les modifications inscrites au journal.
   GenJey Studio crée le nouveau projet dans son propre sous-dossier et refuse d’en écraser un autre.
2. **Ctrl+I** puis sélectionnez ensemble vos deux WAV, MP3 ou FLAC. Chaque fichier arrive au
   début d’une piste distincte. Vérifiez le poids des copies et le pic temporaire
   annoncés avant de confirmer l’import. Une durée inconnue rend l’estimation partielle.
   L’arrangement cadre les deux morceaux. Pour les placer directement à la suite
   sur une seule piste audio, déposez-les sur cette piste.
3. **Glissez le milieu du clip** pour changer son départ ou le déplacer sur une autre
   piste audio. Avec **Ctrl** maintenu dès le clic, vous créez une copie. **Échap**
   annule le geste. **G** bascule entre placement libre et grille. Le menu de grille
   propose mesures, noires, subdivisions et triolets. **Maj** la suspend pour un geste.
4. **Tirez le bord gauche ou droit** pour rogner, puis tirez vers l’extérieur pour
   retrouver l’audio disponible. Un double-clic en mode pointeur cadre le clip si les
   poignées sont trop proches. Les triangles des coins supérieurs règlent les fondus.
   En mode **Rogner**, durée disponible et hauteur dépendent du réglage actuel du clip.
5. Faites un clic droit sur le clip audio dans l’arrangement et choisissez **Couper ici**
   pour le scinder à l’endroit du clic en tenant compte de la grille. **Couper au curseur**
   utilise la position de la tête de lecture. Pour le faire au clavier, sélectionnez le clip,
   cliquez sur la **règle** ou sur l’onde de l’éditeur audio puis appuyez sur **S**.
   Le bouton **Couper** agit au curseur. Vous pouvez aussi activer les **ciseaux**
   avec **B**, cliquer aux points de coupe puis quitter avec **Échap**. Pour couper dans
   un fondu, réduisez-le d’abord. La coupe et le rognage fonctionnent dans les deux sens
   sur un clip audio simple. Une prise composite inversée doit revenir en lecture normale.
6. Pour extraire un passage, **glissez sur la forme d’onde du bas**. Réglez les deux
   bornes en secondes ou en noires depuis le début du clip. Pour partir de la tête,
   ouvrez **Extrait** et choisissez un temps ou 1, 2, 4 ou 8 mesures. Les actions
   précédente et suivante déplacent la sélection d’une durée identique dans le clip.
   Les options qui dépassent ses limites sont grisées. **Voir** ou **Cadrer l’extrait**
   agrandit la sélection. **Tout** rétablit la vue. **Garder** conserve l’extrait à sa position,
   **Scinder** le détache en conservant les côtés et **Retirer** laisse un silence sur
   ce clip. Une seule annulation restaure l’état précédent. Le bouton **Détail** affiche
   environ 128 trames autour du début de la plage ou de la tête de lecture.
   Pour comparer deux clips, utilisez **+** ou **−** puis changez de sélection.
   Chaque cran change le zoom d’un facteur 1,25. Un clip plus court que la
   fenêtre tient en entier et le suivant retrouve votre échelle temporelle.
   **Tout** remet l’éditeur en cadrage automatique.

   Le bouton **×1** près du nom du clip et **Affichage → Formes d’onde**
   permettent de grossir le tracé jusqu’à **×8**. Les couleurs distinguent les
   crêtes de l’énergie moyenne **RMS**, plus claire. Le niveau de la source
   reste commun à tous les clips, avant gain et effets. Le mode **Stéréo automatique**
   sépare les canaux à partir de 56 pixels de hauteur utile. Vous pouvez imposer
   **Canaux séparés** ou **Canaux réunis**. Les préférences sont locales.
   Maintenez **Maj** pour ignorer la grille musicale et viser une trame quand
   les échantillons sont visibles. **Tout** revient à l’aperçu complet.
   Les prises composites conservent les crêtes agrégées.

   Pour adoucir une attaque ou une fin, glissez la poignée orange de gauche
   ou de droite en bas de la forme d’onde. **Échap** annule le geste.
   Cliquez sur **Noires** pour passer en millisecondes. L’inspecteur permet
   d’appliquer aux deux extrémités **5 ms**, **50 ms** ou **Sans**.
   Cliquez sur l’unité du gain pour saisir une valeur en dB.
   **Détail** agrandit la zone étudiée et **Retour** restitue la vue précédente.
7. **Pour enchaîner les morceaux dès l’import**, sélectionnez celui que vous voulez
   lire en second et cliquez sur **Enchaîner**. Choisissez le clip précédent,
   saisissez la durée du fondu en secondes puis confirmez. Avec **5**, GenJey Studio décale
   le second clip pour superposer ses cinq premières secondes aux cinq dernières du
   premier et règle les deux fondus. **0** place les clips bout à bout en gardant
   leurs fondus existants. Si vous avez déjà placé les clips, cliquez sur la paire
   proposée en bas du dialogue pour utiliser le chevauchement actuel sans déplacer
   les clips. **Ctrl+Z** annule toute la transition en une opération.
8. **F8** ouvre **Pistes et effets** dans sa propre fenêtre. Vous pouvez
   continuer le montage pendant que la table de mixage reste ouverte.
   Cliquez sur **Relier des pistes**,
   gardez **Nouvelle tranche partagée**, nommez le bus, cochez les pistes et
   cliquez sur **Créer et relier**. La nouvelle tranche reçoit les sorties des
   pistes cochées. Ses effets traitent leur somme. **Entrées…** modifie cette
   liste et **Ctrl+Z** annule toute l’affectation. Pour envoyer une seule
   piste vers un bus existant, faites un clic droit sur son nom dans
   l’arrangement et choisissez **Sortie de la piste**.
   **F3** ouvre la console compacte. Sélectionnez une piste, ajustez son volume et son
   panoramique. **M** coupe la piste et **S** sur la tranche l’écoute en solo.
   Cliquez sur **+ FX** dans l’en-tête d’une piste ou sa tranche. Une fois un
   effet ajouté, le même bouton indique le nombre d’inserts. Réglez le
   potentiomètre principal, cliquez sur le nom pour les détails ou sur **⋮**
   pour changer l’ordre. **Bypass tout** permet de comparer avec le signal sec.
   **F5** ouvre l’éditeur de la piste. Choisissez son premier traitement, puis
   **+ Effet** pour en ajouter jusqu’à quatre. Les onze choix comprennent le
   filtre passe-bas, la saturation, l’EQ, le compresseur, les deux delays,
   les trois réverbérations, le chorus et le phaser. **Gérer…** permet de
   réordonner les effets. Dans **Inserts**, sélectionnez le nom de l’effet
   puis la corbeille **Retirer**, à droite du bouton **Éditeur**. Le retrait
   concerne toute la piste. **Ctrl+Z** restaure l’effet, ses paramètres et
   sa position dans la chaîne. **Isoler + FX** donne au clip sa propre piste.
   - **EQ paramétrique**. Cliquez dans une zone libre du graphique pour
     ajouter un point, jusqu’à sept par insert. Le glisser horizontal règle
     la fréquence, le glisser vertical règle le gain. La molette resserre
     ou élargit la bande. Un clic droit change la forme du filtre.
   - **Compresseur**. Glissez le point turquoise pour le seuil et la poignée
     orange pour le ratio. Pendant la lecture, surveillez **Réduction en direct**.
     Pour faire baisser la basse à chaque grosse caisse, choisissez la piste
     de grosse caisse dans **Détecteur** sur le compresseur de la basse.
9. **Espace** démarre la lecture avec une sortie JACK/PipeWire opérationnelle.
   Appuyez à nouveau pour arrêter et revenir au point de départ de l’écoute.
   Le bouton **Pause** garde la position atteinte. **Début** revient à zéro.
   Après **Tab** ou un clic sur une commande, **Espace** pilote toujours la lecture.
   **Entrée** active le bouton ciblé. Dans un nom ou une recherche, **Espace**
   écrit un espace. Dans **Synchroniser** et la préécoute WAV, **Espace**
   démarre ou arrête l’écoute locale.
   **Ctrl+L** boucle l’extrait sélectionné ou, à défaut, tout le clip. Appuyez
   de nouveau pour libérer la boucle. **F** active le suivi de la tête de lecture.
10. **Ctrl+S** sauvegarde le projet modifiable. Attendez la confirmation en bas de
    fenêtre. **Exporter** ou **Ctrl+E** ouvre les réglages de qualité et de durée.
    Pour vérifier une coupe, mettez en pause et placez le curseur dessus avant
    d’ouvrir **Ctrl+E**. **Écouter au curseur** rejoue un extrait du mix avec les
    échos et réverbérations issus des clips précédents. La préécoute requiert
    PipeWire et se fait avant plafond de crête et encodage.
    Choisissez **Réf. d’écoute** pour une référence flottante à la fréquence du
    moteur, ou **Studio** pour un premier mix en PCM 24 bits à 48 kHz, puis
    **Parcourir…** et un nouveau nom. Validez avec **Exporter le WAV**.

## Vérifier le raccord

Cliquez sur l’effet à régler dans la tranche de **F8**. Le bouton **Crête**
retrouve la piste la plus forte. Appuyez sur **F9** puis **Espace** et passez
brièvement en mono pour juger le raccord. Les vumètres et le spectre continuent
de mesurer le master stéréo. [Consulter les mesures](PRODUCTION_GUIDE.md#contrôler-le-master-en-lecture).

## Masteriser le morceau

Mettez le transport en pause et appuyez sur **F7**. Après l’analyse, cliquez
sur la forme d’onde et appuyez sur **Espace**. Cliquez ailleurs pour changer
de passage en cours de lecture. Pour comparer le même refrain, faites glisser
la souris sur la zone à répéter. **L** quitte la boucle et **Espace** ramène
au point de départ. Passez de **A Mix d’origine** à **B Master** sans couper
la lecture. Gardez
**Volume comparable** pour juger les timbres et la dynamique. Désactivez-le
pour entendre la différence de niveau. Cliquez sur **Parcourir…**, donnez
un nom inédit au WAV puis choisissez **Exporter le master**. Vos pistes et vos
inserts restent modifiables. [Comprendre les mesures et les profils](PRODUCTION_GUIDE.md#mastering-automatique).

## Organiser sa fenêtre

- Glissez le titre pour déplacer la fenêtre. Un double-clic sur le titre agrandit
  la fenêtre ou lui rend sa taille précédente. Glissez un bord ou un coin pour la redimensionner.
- Cliquez sur **Disposition** en bas à droite pour passer du montage au mixage.
  Dans le projet, **F3** bascule la console compacte, **F4** agrandit temporairement
  l’arrangement et **F8** ouvre le mixeur ou le ramène au premier plan.
- Dans le mixeur, **Ctrl+F** recherche une piste. **F4** affiche ou masque les inserts.
  En largeur réduite, passez d’une vue à l’autre avec **Console**, **Pistes** et **Inserts**.
  **Projet** ramène le montage au premier plan. Fermer le mixeur laisse le projet ouvert.
  Le mixeur retrouve sa taille à la prochaine ouverture. Sous Wayland, le bureau choisit sa position initiale.
- Appuyez sur **F1** dans chaque fenêtre pour chercher un geste ou un raccourci.
- Les trois boutons de panneau, en bas à droite, commandent la bibliothèque,
  l’éditeur et l’inspecteur. Quand la largeur manque, donner la priorité à
  un panneau latéral masque l’autre jusqu’à ce que la fenêtre s’élargisse.
- Glissez un séparateur pour régler la taille d’un panneau. Un double-clic
  restaure la taille automatique. Au clavier, utilisez **Tab**, les flèches
  puis **Début** pour rétablir la taille. La disposition est conservée à la fermeture.
- **Ctrl+F** ouvre la recherche de la bibliothèque. Choisissez **Clips**,
  **Pistes** ou **Sons** pour la filtrer. **Créer** propose les instruments.
- **Ctrl+P** retrouve une commande par nom, mot-clé ou raccourci. Les flèches
  changent la sélection. Appuyez sur **Entrée** pour exécuter la commande.
- Le bouton **⋯** de chaque piste donne accès à son menu, dont la suppression.
  Pour ajouter un traitement, ouvrez **+ Effet…** dans l’inspecteur du clip.
  La chaîne traite toute la piste. **Isoler + FX** donne au clip sa propre piste.
  Dans la console, cliquez sur la valeur d’un paramètre d’effet, saisissez-la
  avec un point ou une virgule puis validez avec **Entrée**. **Échap** annule la saisie.

## Caler deux morceaux à l’oreille

1. Sélectionnez le morceau entrant et cliquez sur **Synchroniser**. Choisissez
   **A** pour la référence et **B** pour le titre entrant. Utilisez deux clips audio
   simples lus à l’endroit. L’analyse se fait localement sur les 90 premières
   secondes au maximum de chaque extrait.
2. Corrigez le tempo si nécessaire, avec **÷2**, **×2** ou une valeur saisie.
   **Premier temps** indique en secondes la distance depuis le début de l’extrait
   source jusqu’au premier temps choisi. Une attaque détectée peut se trouver sur
   un autre temps de la mesure. L’alignement suppose un tempo constant. Après
   une coupe, GenJey Studio conserve la phase et cherche le premier temps d’une mesure
   dans la partie restante. Complétez les champs vides si l’analyse est incertaine.
3. Visez 4, 8 ou 16 mesures ou une durée en secondes. GenJey Studio cale le premier temps
   de B sur la mesure de A la plus proche. **Décalage B** ajuste ensuite le départ
   en millisecondes. Le recouvrement réel dépend donc des deux repères.
   À 125 BPM vers 120 BPM, B s’allonge à 104,17 % en conservant sa hauteur.
4. Mettez le transport en pause. **Écouter la boucle** prépare le mix candidat
   et le joue sur la sortie PipeWire par défaut, avec deux secondes de contexte
   de chaque côté si disponibles. **Arrêter** permet d’affiner les réglages.
   **Annuler** laisse le projet et la tête de lecture en place. **Appliquer**
   inscrit les repères source, la durée de B, le déplacement et les deux fondus
   en une opération annulable. L’aperçu requiert `pw-play` du paquet `pipewire-bin`.
5. **Puissance constante** convient souvent aux titres différents. Surveillez
   le niveau du master pendant le chevauchement. Pour deux copies très corrélées,
   comparez avec le fondu linéaire en décochant cette option.

**M** permet d’ajouter, nommer, déplacer et supprimer des repères temporels.
Avec la grille active, la tête, les repères et les bords voisins attirent le clip
à moins de sept pixels. **Maj** libère le placement pour le geste en cours.
Le menu Projet permet de conserver la position de l’audio en secondes lors
d’un changement de tempo du projet. Les notes conservent leur position musicale.

**Rogner** récupère ou masque le son existant. Cliquez sur **Bord · Rogner**
pour passer en **Étirer**, puis tirez le bord droit entre 80 et 125 % de
la durée d’origine. Réglez séparément la hauteur en demi-tons de −12 à +12,
avec deux décimales si besoin. Revenez à zéro pour retrouver la hauteur initiale.
Le calcul emploie le filtre Rubber Band de FFmpeg. Les deux commandes
conservent le fichier original. Le menu d’unités permet les noires, les secondes,
les millisecondes et les trames de sortie. Les boutons ±1 ms déplacent le clip.

**Normaliser** règle le gain pour viser −1 dBFS sur le plus fort échantillon des
deux canaux avant fondus, inserts et mixage. Si l’extrait est silencieux ou
demande plus de quatre fois le gain, le réglage reste intact. En lecture,
cliquez sur un vumètre pour effacer ses crêtes mémorisées. Un dépassement de
0 dBFS signale un risque d’écrêtage du rendu PCM entier.

## Supprimer une piste

Dans l’arrangement, faites un **clic droit sur le nom de la piste** à gauche des clips,
puis cliquez sur **Supprimer la piste**. Vous pouvez aussi sélectionner la piste et utiliser
**Projet → Supprimer la piste** ou le bouton de l’onglet **Piste** à droite.
La piste et ses clips disparaissent du montage. Les fichiers audio sont conservés.
**Ctrl+Z** restaure la piste. Pour retirer seulement un clip, sélectionnez-le et appuyez sur **Suppr**.

Si la commande est grisée, réactivez d’abord une piste gelée ou retirez ses régions
de prise dans le lanceur. Pour un groupe, utilisez **Pistes / FX** pour le dissoudre.

## Déplacer et découper plusieurs pistes ensemble

Glissez depuis un espace vide pour encadrer plusieurs clips ou cliquez dans
l’arrangement sur le premier clip. **Ctrl+clic** sur les autres
clips les ajoute ou les retire. **Ctrl+A** sélectionne tous les clips de
l’arrangement. Le double soulignement distingue le clip principal, celui que
montrent l’inspecteur et l’éditeur audio. **Maj+5** cadre le groupe.

Glissez le milieu d’un clip sélectionné pour décaler le groupe sur ses pistes.
**Alt+←** et **Alt+→** décalent d’un pas de grille ou de 10 ms en placement
libre. **Ctrl+glisser** copie le groupe à la destination. **Ctrl+D** le répète
à la suite en conservant les écarts. **Ctrl+C** copie, **Ctrl+X** coupe et
**Ctrl+V** colle à la tête sur les pistes d’origine avec les écarts du groupe. Les copies partagent les mêmes fichiers
audio et traversent les mêmes effets de piste. Les courbes de piste et d’insert gardent
leur position absolue. Une courbe de clip suit sa propre source.

Cliquez sur la règle puis appuyez sur **S** pour couper simultanément les clips
audio sélectionnés qui traversent la tête de lecture. Les parties de droite
deviennent la nouvelle sélection. **Suppr** retire la sélection. **Ctrl+Z**
annule le geste entier. **Échap** annule un geste en cours ou, au repos,
revient au seul clip principal. Les commandes du clic droit restent locales au
clip visé.

## Jouer le raccord et garder ses réglages

1. Choisissez une piste, ouvrez **Automation** et sélectionnez une cible.
   Pour une entrée progressive du second titre, choisissez le gain du clip.
   Le point zéro marque son début. Pour ouvrir un filtre sur la piste entière,
   ajoutez le filtre puis sélectionnez-le dans les cibles de l’éditeur.
2. En lecture, choisissez **Touch** et déplacez le curseur. Avec **Réduire**,
   vous pouvez aussi utiliser le réglage de la console pour une piste ou un effet.
   **Terminer** produit un brouillon. Relisez les points et cliquez sur
   **Appliquer** pour garder la passe. **Ctrl+Z** annule cette édition.
3. Quand le traitement convient, arrêtez la lecture et choisissez
   **Projet → Geler la piste après effets**. Le gel produit un WAV stéréo
   float32 dans le projet. Il peut consommer environ 220 Mio pour dix minutes
   à 48 kHz, et autant en temporaire pendant la publication. Le volume,
   le panoramique et les départs restent accessibles. **Réactiver la piste
   gelée** dans l’inspecteur ou le menu Projet permet de modifier le montage et les effets. Le fichier est conservé
   pour l’historique.
4. Dans **Lanceur**, ouvrez le panneau de prise, armez, lancez la lecture puis
   jouez vos scènes. Terminez et choisissez la passe à garder. **Valider la passe**
   crée des régions superposées au montage. Revenez à l’arrangement pour les lire
   ou les exporter. Vous pouvez ajuster ou désactiver les régions. **Récupérer**
   ouvre le dernier point de reprise de ce projet après une interruption.

## Se repérer

| Action | Geste |
|---|---|
| Agrandir l’arrangement et retrouver les panneaux | F4 |
| Régler les effets de la piste | F5 |
| Ajouter ou mémoriser une chaîne d’effets | F6 |
| Ouvrir ou gérer les projets favoris | Ctrl+Maj+O |
| Zoomer autour du pointeur | Ctrl + molette |
| Parcourir le temps | Maj + molette ou glisser avec le bouton central |
| Régler la hauteur des pistes | Alt + molette |
| Cadrer le contenu ou la sélection de la vue active | Ctrl+Début ou Maj+5 |
| Annuler ou rétablir | Ctrl+Z ou Ctrl+Maj+Z |
| Aide ou recherche de commande | F1 ou Ctrl+P |

Cliquez dans l’arrangement pour activer ses raccourcis à une lettre. Dans les
champs de saisie, ces touches servent à écrire.

**Espace disque.** GenJey Studio conserve les sources du projet, dont une version WAV
pour chaque MP3 ou FLAC importé. Deux morceaux stéréo de 3 minutes à 44,1 kHz représentent
environ 121 Mio de WAV float32 au total. Un export stéréo PCM16 à 48 kHz de
3 minutes prend environ 33 Mio supplémentaires. Les découpes, les déplacements
et les copies de clips référencent la source existante. Supprimer un clip ou
annuler un import conserve les médias. La copie autonome duplique les médias
dans un nouveau dossier.

**Exporter** estime le poids du fichier selon la fréquence, la plage
et la profondeur choisies. La résonance naturelle peut augmenter cette estimation.
Lorsque le volume indique sa capacité disponible, GenJey Studio contrôle les copies des
sources, le décodage, la copie autonome et la taille finale du WAV avant rendu.
Une vérification ne réserve aucun octet. D’autres applications ou des quotas
peuvent encore limiter l’écriture.

Pour obtenir les fichiers à remixer ailleurs, ouvrez **Exporter**
puis cochez **Pistes séparées**. Choisissez un nouveau dossier. Chaque piste ou
bus actif qui rejoint directement le master fournit un WAV stéréo float32.
Une piste envoyée entièrement à un bus se retrouve dans ce bus. Un retour
commun sort une seule fois. Le fichier `stems.json` associe noms et fichiers.
Pour retrouver le mix, alignez les WAV au même départ à gain unitaire sans
ajouter d’inserts. Voir le [guide de production](PRODUCTION_GUIDE.md).

## Autre parcours avec un sample et des effets

1. **Importer ▾ → WAV / MP3 / FLAC**, ou **Ctrl+I** : choisir votre sample. Une piste
   Audio, un clip sélectionné et sa forme d’onde apparaissent après préparation.
   Vous pouvez aussi glisser le fichier depuis le gestionnaire de fichiers vers
   la timeline : sur une piste **Audio**, la position du pointeur fixe le début ;
   sous les pistes existantes, une nouvelle piste est créée. Le **Navigateur**
   accepte aussi le dépôt et crée une piste au début du projet. Un indice montre
   la cible ; Instrument/Bus/Group/Master ne reçoivent pas de clip audio.
   Jusqu’à 16 fichiers : sur une piste, ils sont placés à la suite ; ailleurs,
   une nouvelle piste par fichier, au même début. **Ctrl+Z** annule le lot entier.
2. Sélectionner le clip, puis cliquer **+ Delay** et **+ Reverb 2** dans l’inspecteur à droite.
   **F6** propose aussi **Réverbération longue** pour ajouter une salle de 12 secondes.
   Cliquer sur le nom de l’insert. Choisir la division **1/8** pour le delay,
   passer à l’onglet **Reverb 2**, puis essayer **Cathédrale** ou **Immense**.
   Modifier **Durée** pour allonger la résonance et **Taille** pour changer l’espace.
   Sur une ancienne réverbération, choisir **Reverb 2 · 12 s**.
   Basculer entre **A**
   et **B** pour écouter l’avant et l’après du réglage sur chaque effet.
   Garder un mix partiellement sec pour entendre le son original et les queues.
3. **Copier** dans l’éditeur du bas, puis glisser la copie dans l'arrangement. Le champ **Début**
   et **Placer** permettent une position précise en beats. **Ctrl+Z** annule ;
   **Ctrl+Maj+Z** rétablit.
   Chaque sample garde son propre nom. **Clic droit sur le clip**, ou **⋯** dans
   l’inspecteur/la liste, ouvre les mêmes actions : **Renommer**, **Dupliquer**,
   **Supprimer**, **Isoler + FX**. Un nom modifié concerne cette copie uniquement ;
   **Hériter du nom** reprend celui du pattern ou de la piste. **F2** renomme le
   clip qui a le focus ; **Suppr** le retire, **Ctrl+Z** le restaure. La piste,
   ses effets et les fichiers médias restent conservés. Suppr dans un champ de
   texte continue d’éditer le texte ; au piano, elle reste réservée aux notes.
4. Les inserts sont communs à la piste. Pour régler la copie séparément,
   sélectionner celle-ci puis **Isoler** dans l’éditeur (Isoler + FX) : une nouvelle piste avec ses propres
   paramètres conserve le média. Quatre inserts au maximum par piste.
5. **Lire / Espace** pour écouter si JACK/PipeWire est accessible. La sortie
   active et les erreurs du moteur sont visibles. L'import n'active pas le micro.
6. **Sauver / Ctrl+S**, puis attendre la confirmation durable en bas de fenêtre.
   Cela enregistre votre travail dans le dossier projet. La capture microphone
   est une autre action, disponible dans **Entrée audio**, avec source et cible
   choisies explicitement.
7. Cliquez sur **Exporter** ou appuyez sur **Ctrl+E**. Choisissez la qualité
   et un **nouveau** nom comme `premier-mix.wav`. La résonance finale peut
   rester **Naturelle** ou durer entre 0 et 60 secondes. Le rendu fonctionne
   sans périphérique et inclut les effets de l’arrangement. Enregistrez d’abord
   votre performance dans l’arrangement si vous utilisez le lanceur.

Vous pouvez choisir directement **`../ring.mp3`** à l’étape 1 ; la préparation
manuelle de `audio-prepared/ring.wav` n’est plus nécessaire. L’original externe
reste intact. GenJey Studio décode les MP3 et FLAC en WAV float32 en arrière-plan, conserve
fréquence/canaux et copie ce média immuable dans le projet. Celui-ci se rouvre
et s’exporte sans le fichier d’origine. Conservez les originaux si vous souhaitez
également les archiver.

Les imports MP3 et FLAC utilisent **`/usr/bin/ffmpeg` 8 avec protocole `fd`**.
Le paquet le déclare comme dépendance. Le lanceur local n’installe rien.
Les projets déjà importés restent lisibles si FFmpeg est absent. GenJey Studio accepte
les WAV PCM/float, MP3 et FLAC natifs mono ou stéréo entre 8 et 192 kHz.
Les fichiers Ogg FLAC, AAC et OGG restent hors périmètre. Le projet est limité
à une heure de montage. La préparation d’un plan dispose de 512 Mio.
Les longues sources audio simples sont lues par blocs dans un pool de 64 Mio
au maximum par plan. La transposition ou l’étirement d’une longue source demande
un fichier temporaire privé partagé entre ses coupes. GenJey Studio limite leur total
à 640 Mio. Le dernier lecteur libère ce stockage. Le lanceur local préfère
un répertoire `/tmp` en mémoire si au moins 1 Gio y est libre au lancement.
Sinon, il utilise le répertoire privé `.tools/session-tmp`. Sur les longues sources,
le curseur peut rester brièvement en place après un saut pour conserver le début du son.
Si « Audio en retard » apparaît,
le moteur a rencontré une page manquante. Pendant un export, une lecture impossible
interrompt le rendu pour éviter de publier une lacune silencieuse. Le décodeur externe dispose
de 60 secondes par fichier. Un import peut nécessiter un espace de travail
temporaire en plus du WAV publié. Une préparation déjà publiée peut subsister si
un autre fichier du lot échoue.

Si le périphérique manque, l'édition et l'export restent possibles. Le mode
explicite suivant désactive la sortie sonore :

```sh
STUDIO_NO_AUDIO=1 studio "$HOME/MonPremierMix"
```

La validation Qt hors écran et les rendus réels ne qualifient pas l'écoute du
poste. Wayland/X11, le périphérique physique et Orca restent à vérifier sur une
session accessible. Les [critères de la version 1.0](V1_RELEASE_GATES.md)
détaillent les vérifications en attente.

Pour un essai sans médias personnels, créez une
[démo de cinq pistes](REFERENCE.md#essayer-les-démos) avec `reference-demo`.

Pour une prise microphone/instrument, ouvrir **Entrée audio**, choisir les ports
JACK et la piste Audio, puis enregistrer. Le transport montre la durée réelle
du signal capturé, la destination et « Finalisation » après l’arrêt, puis
« Publication » pendant la création du média/clip. Sélectionner une autre piste
ne déplace pas cette destination. « Synchronisation… » signifie que des frames
écrites ne sont pas encore acquittées sur disque ; le dialogue donne les trois
compteurs exacts. Attendre aussi la confirmation de sauvegarde du projet avant
fermeture. Ces indicateurs ne mesurent pas la latence physique.

La commande `capture-demo` crée une démonstration de prise avec ses fichiers
bruts et son journal. Elle permet d’essayer la récupération sans microphone.

**Navigation.** Ctrl+molette zoome sous le pointeur, Maj+molette défile dans le
temps, bouton central glissé déplace la vue ; Alt+molette change la hauteur des
pistes dans l’arrangement. Cliquer une vue lui donne le focus : Page↑/Page↓,
flèches, Ctrl+Début (tout) et Maj+5 (sélection) agissent sur cette vue.
F1 liste les gestes ; les champs de texte gardent leurs touches. Les réglages
FX sont non modaux : fermer par leur bouton ou Échap. La barre titre déplace la
fenêtre via le système, double-clic agrandit/restaure ; contrôles à droite.


Le [guide de production](PRODUCTION_GUIDE.md) présente l’automation, les formats
WAV, le dither et la copie autonome. Pour un rendu immédiat en 16 bits à 48 kHz,
ouvrez la flèche à droite d’**Exporter** et choisissez **Export rapide**.
