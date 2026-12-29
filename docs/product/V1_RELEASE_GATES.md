# GenJey Studio 1.0.0 stable · Capacités et qualification

Cette version cible la production locale avec les instruments et effets intégrés.
Les parcours de montage, de mixage et de livraison WAV ont des essais reproductibles.
La campagne matérielle et l’hébergement CLAP du cahier des charges restent ouverts.
Pour une prestation en direct, vérifiez votre configuration et conservez une copie
du projet avec ses médias. Certains anciens exécutables de développement ignorent le verrou de dossier.

Les essais de l’interface, du moteur et des migrations portent sur la même révision.
La colonne de droite détaille ce qui reste à qualifier ou à développer.

| Domaine | Périmètre 1.0.0 | Prochain critère de validation |
|---|---|---|
| Montage | Crêtes et énergie RMS par canal, échelle temporelle commune, miniature interactive, historique de cadrage et poignées de fondu, sélection par mesures, import multiple, sélection multipiste, déplacement, copie, grille, rognage, échantillons, coupes inversées simples, presse-papiers, repères, synchronisation avec préécoute, boucle et fondu à puissance constante | Définir les coupes sur prises composites inversées et la gestion de leurs courbes. Qualifier les gestes sur le poste réel |
| Composition et MIDI | Piano, pas et liste partagent les mêmes notes. Sampler, batterie, synthèse, import et export SMF, contrôleurs, sustain, sortie MIDI par piste, décompte, punch et sélection de passe | Mesurer la gigue et la latence sur matériel ALSA et vérifier la reprise après débranchement |
| Prises et mixage | Console F8 avec accès aux inserts et aux crêtes, moniteur F9 et écoute mono, 128 pistes avec bus et groupes, affectation des entrées en lot, vumètres de crête stéréo, préécoute des gestes de mixage, onze effets internes, réglages rapides par piste, éditeur F5 avec comparaison A/B, chaînes mémorisables et retour de réverbération, décompte, punch, prises multiples et compilation, groupes, bus, sidechain, compensation de latence | Tester duplex, écoute directe et compensation sur interface physique. Mesurer le trajet réel des niveaux sur interface |
| Arrangement et lanceur | Choix explicite de la source, lancement de scènes atomique, copies de notes liées ou indépendantes, capture des transitions dans des régions éditables | Qualifier les longues prises de scènes sur scène avec un appareil MIDI |
| Automation | Gain et panoramique par piste et clip, un paramètre continu par insert, passes Touch, Latch et Write audibles avec moteur actif et validation en une opération | Évaluer la précision des gestes à la console et du retour à Read sur une interface physique |
| Production | Mastering F7 avec préécoute A/B sur le morceau entier et boucle réglable, préécoute au curseur, quatre profils WAV, calcul à la fréquence du moteur et conversion finale jusqu’à 192 kHz, PCM 16 ou 24 bits et flottant 32 bits, dither, plafond de crête optionnel, plage, résonance, copie autonome, sorties séparées additives, normalisation de crête, durée et hauteur indépendantes, gel de piste réversible | Qualifier les artefacts sur contenu varié et la charge de sessions complexes |
| CLAP | Inserts internes. Aucun hôte externe livré | Isoler analyse et exécution des plug-ins. Tester effet et instrument, état, paramètres, latence, interface, arrêt et panne |
| Médias et stockage | Verrou de dossier, favoris locaux, prises protégées, WAV, MP3 et FLAC, préparation par extraits, aperçu détaillé indépendant, estimation de lot, contrôles d’espace, lecture par anticipation et partage des transformations | Qualifier les cas de forte charge et de disque saturé sur volume réel |
| Qualification Ubuntu | Barre de titre intégrée, panneaux redimensionnables, tests Qt hors écran, paquet local, comparaisons de rendus | Vérifier Wayland, X11, Orca, mise à l’échelle physique, installation et désinstallation. Mesurer la session H0 de 30 minutes et les temps de réponse de l’interface |

Les mesures de latence, l’écoute sur interface physique et les essais
d’accessibilité restent à réaliser. VST3 et LV2 sont prévus pour une version ultérieure.
Le [journal des versions](../../CHANGELOG.md) indique ce qui est livré.
