# Scènes et lecture par piste

Le dossier inclut le projet et les médias nécessaires à son ouverture. Pour recréer les exports et comparaisons décrits ci-dessous dans un dossier neuf, lancez `studio-render launcher-demo NOUVEAU_DOSSIER`.

Ouvrir `cargo xtask run examples/launcher`. Arrangement : trois samples originaux
et un synthétiseur. La première piste possède Delay puis Reverb. Lanceur : Couplet
(noire), Variation (mesure) et Arrêt explicite. Démarrer le transport, choisir la scène puis la cellule ;
Lancer, Arrêter clip ou Reprendre agissent uniquement sur sa piste. En pause, le lancement reste en attente de la reprise. Cellule vide
= ne rien changer. Sélectionner ne lance ni n’arme. Copier reste indépendant,
les inserts sont communs à la piste ; Isoler+FX crée une chaîne indépendante.

`launcher-arrangement.wav` est l’export du document. `launcher-preview.wav` est
un script de contrôle exécuté par le même moteur : deux lancements à la noire,
variation à la mesure, arrêt silencieux, retour Arrangement puis arrêt des notes.
Les reçus sample-exacts sont dans launcher-evidence.json. Ce script ne représente
pas une capture durable des gestes utilisateur ; cette fonction suit dans M4-B.
137,125BPM/48kHz, preview10beats+2secondes, PCM16 stéréo.

Tous les sons sont synthétiques et redistribuables. Sources/media immuables,
projet schema8, save/reopen et quanta137/257 bit-identiques. Aucun périphérique
réel n’a été utilisé pour ces WAVs.
