# Prise originale stéréo — fixture reproductible

Le dossier inclut le projet et les médias nécessaires à son ouverture. Pour recréer les exports et comparaisons décrits ci-dessous dans un dossier neuf, lancez `studio-render capture-demo NOUVEAU_DOSSIER`.

```sh
. scripts/env.sh
cargo xtask run examples/capture
cargo run --locked -p studio-render -- capture-demo DOSSIER_NOUVEAU
```

Deux sinusoïdes originales de 220/330 Hz avec enveloppe de deux secondes entrent
dans le pool RT puis le writer réel. 96 000 frames float32 stéréo à48kHz sont
confirmées durables et copiées dans le média immuable. Le clip commence à0,5beat
à120BPM. Un EQ peaking à220Hz/Q1/−6dB traite ensuite la piste.

`capture-mix.wav` et `capture-reopened.wav` proviennent du moteur commun ; ils
sont identiques. `audio-evidence.json` contient frames, pic et SHA256 vérifiés.
Le dossier `recordings/take-1` conserve le PCM, son journal et le WAV original.
Undo enlève le placement sans supprimer ces médias.

```sh
cargo run --locked -p studio-render -- recover-capture examples/capture/recordings/take-1
```

Cette commande crée un WAV récupéré distinct ; les originaux restent intacts.
La démo utilise une entrée synthétique, pas un microphone. Elle vérifie le trajet
capture/stockage/édition/rendu, sans mesurer duplex ni latence physique.
