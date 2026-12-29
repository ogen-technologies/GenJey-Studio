# Capture originale en boucle

Le dossier inclut le projet et les médias nécessaires à son ouverture. Pour recréer les exports et comparaisons décrits ci-dessous dans un dossier neuf, lancez `studio-render loop-capture-demo NOUVEAU_DOSSIER`.

Ouvrir avec `. scripts/env.sh` puis `cargo xtask run examples/loop-capture`.
Le clip est un comp de quatre passages, sur une piste Audio et un WAV brut
continu à48kHz. Boucle [6000,54000) frames : première prise partielle de36000
frames, deux complètes de48000, dernière partielle de12000. Le passage3 est
sélectionné ; les autres sources demeurent disponibles dans « Prises / comp ».

`loop-mix.wav` provient du moteur commun. Source brute exacte, undo/redo,
recovery, réouverture et copie autonome sont vérifiés par `audio-evidence.json`.
La source est un signal synthétique original redistribuable sous MIT.
Aucun microphone, périphérique ni écoute physique n'est validé par cette démo.
Le producteur offline attend le writer ; le callback de production n'attend pas.

Reproduire dans un nouveau dossier :

```sh
cargo run --locked -p studio-render -- loop-capture-demo NOUVEAU_DOSSIER
```

`--short` crée la même structure sur une boucle960frames pour les interactions
Qt contrôlées. Il ne change pas les limites du moteur ou du writer.
