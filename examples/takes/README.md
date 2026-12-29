# Prises originales et comp

Le dossier inclut le projet et les médias nécessaires à son ouverture. Pour recréer les exports et comparaisons décrits ci-dessous dans un dossier neuf, lancez `studio-render takes-demo NOUVEAU_DOSSIER`.

Projet synthétique redistribuable : deux mélodies à44,1kHz, clip trimmé137frames,
comp A puis B, fondu local442frames. Tous les médias et le manifeste6 sont inclus.
`original-trim.wav` et `converted-transparent.wav` sont identiques ;
`comp-mix.wav`, `comp-reopened.wav` et `portable-copy/comp-mix.wav` aussi.
La copie autonome ne dépend pas du dossier sources. `audio-evidence.json` donne
les dimensions/empreintes et la portée CORE_HEADLESS, sans validation d'écoute.

Depuis Studio : `. scripts/env.sh`, puis `cargo xtask run examples/takes`.
Choisir le clip et « Prises / comp ». Les sources restent intactes ; modifier
les choix, undo/redo, sauver et exporter utilisent le modèle/moteur communs.
Reproduire avec `cargo run --locked -p studio-render -- takes-demo DOSSIER_NEUF`.
