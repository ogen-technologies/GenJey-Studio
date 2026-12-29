# Corpus original de navigation

Générer un dossier neuf depuis la fixture canonique compilée :

```sh
. scripts/env.sh
cargo run --locked -p studio-render -- ui-corpus nouveau-corpus
STUDIO_NO_AUDIO=1 cargo xtask run nouveau-corpus
cargo run --locked -p studio-render -- export nouveau-corpus corpus.wav 48000
```

64 pistes synthé,2000clips/patterns indépendants,100000notes originales ; aucun
plugin ou média tiers. Le manifeste est sauvegardé par le vrai stockage. Les
parcours Qt utilisent ce document et leurs commandes/journal/undo réels.

Dans « Clips », Fin puis Entrée atteint le dernier clip ; Début puis Entrée
revient au premier. Zoom, densité et déplacement dans la vue n'éditent pas les
notes. Glisser produit une édition ; Échap n'en produit aucune. Les aperçus sont
agrégés ; le détail sélectionné reste exact dans Piano/Pas/Liste.

Ce corpus sert aux assertions structurelles/offscreen. Il ne constitue pas une
mesure de frame time GPU/H0 ni une validation d'écoute ou d'Orca. Voir le rapport
de validation pour les conditions réellement observées.
