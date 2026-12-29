# Mixage original — EQ, compresseur sidechain et réverbération

Le dossier inclut le projet et les médias nécessaires à son ouverture. Pour recréer les exports et comparaisons décrits ci-dessous dans un dossier neuf, lancez `studio-render mixing-demo NOUVEAU_DOSSIER`.

Lancer depuis racine : `. scripts/env.sh` puis `cargo xtask run examples/mixing`.
Créer une copie originale : `cargo run --locked -p studio-render -- mixing-demo NOUVEAU_DOSSIER`.

Basse : EQ90Hz/Q0.8/-3dB puis compresseur -24dB/6:1/attaque1ms/release140ms,
lookahead5ms, gainwet0dB/mix1. Détecteur Batterie, pré-fader/gain1 ; il ne s'ajoute
pas au mix. Accords : send0.3post vers Retour réverbération, room0.6/damping0.4,
100%wet. Sources audio synthétiques originales sous licence MIT,48kHz/stéréo.

mixing-mix.wav et mixing-reopened.wav proviennent du moteur commun, identiques.
bass-bypass.wav et bass-ducked.wav : solo basse, détecteur toujours actif en solo,
compresseur bypass ou actif ;240samples de lookahead conservés dansles deux.
RMS : bypass0.022116 / ducké0.009071 dansce scénario. Aucune écoute physique
qualifiée ici. PDC globale240samples à48kHz, distincte de latence matériel.

Médias immuables dans media/ adressablesSHA256. Les comparaisons
et undo n'effacent pas de sources. Schéma5 ; lecteurs anciens doivent refuser
les nouveaux devices/ports. Queues de rendu bornées, pas réverbération infinie.
