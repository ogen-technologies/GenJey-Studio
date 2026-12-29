# Bus rythmique et retour écho — Studio0.9

Le dossier inclut le projet et les médias nécessaires à son ouverture. Pour recréer les exports et comparaisons décrits ci-dessous dans un dossier neuf, lancez `studio-render routing-demo NOUVEAU_DOSSIER`.

```sh
. scripts/env.sh
cargo xtask run examples/routing
```

Trois WAV synthétiques originaux,120BPM,4/4, quatre secondes de composition.
Batterie et Basse passent dans « Bus rythmique », filtré à6kHz.
Accords garde sa sortie Master ; Accords et le bus alimentent « Retour écho »
par sends post-fader0,35 et0,2. Delay375ms, feedback0,35,100%wet ; aucune
installation de plugin tiers. Tous les médias sont immuables, redistribués MIT.

Ouvrir « Pistes & effets » puis « Routage… ». Choisir le retour et Solo pour
entendre uniquement l'écho ; Undo restaure la demande. Sélectionner Batterie
puis son bus dans la sortie principale. Créer un bus supplémentaire et régler
son mix/inserts. Un cycle refusé laisse le projet et l'historique inchangés.
Pré-fader ignore gain/pan, mute coupe les deux taps. Le gain est linéaire0..2.

| Fichier | Signal réel |
|---|---|
| demo-mix.wav | Sources originales avant bus,4s |
| bus-dry.wav | Sources avec routage rythmique/filtre,4,25s |
| routing-mix.wav | Mix avec retour,8s dont queues |
| return-solo.wav | Retour seul, dry des sources coupé |
| routing-reopened.wav | Même mix après sauvegarde/réouverture, hash identique |

[audio-evidence.json](audio-evidence.json) indique SHA256, dimensions, pic et RMS
PCM16. Mix pic0,493744, RMS0,046568,48kHz/stéréo ; aucun écrêtage. Valeurs
mesurées dans le fichier, pas par écoute matérielle. Les processors internes
annoncent0sample de latence algorithmique ; le test137samples du moteur utilise
un processor contrôlé. La PDC ne prétend pas corriger le retard musical du delay.
Queues limitées à10s globalement, feedback plus long potentiellement tronqué.

Recréer indépendamment : `cargo run --locked -p studio-render -- routing-demo
DOSSIER_NOUVEAU`. Aucun dossier ni fichier existant n'est remplacé. Le paquet
installe le générateur, les démos versionnées restent dans le dépôt.
