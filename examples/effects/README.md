# Samples et inserts — démo originale Studio0.8

Le dossier inclut le projet et les médias nécessaires à son ouverture. Pour recréer les exports et comparaisons décrits ci-dessous dans un dossier neuf, lancez `studio-render effects-demo NOUVEAU_DOSSIER`.

Ouvrir ce dossier avec `cargo xtask run examples/effects` depuis la racine.
Trois pistes Audio à120BPM,8beats ; la première contient filtre800Hz → saturation
Drive4/mix0,65 → delay250ms/feedback0,4/mix0,35, gainpiste0,65. Les autres restent
sèches. Tous les WAV sont des signaux synthétiques originaux, licence MIT.

Sélectionner Batterie puis « Pistes & effets ». Régler le filtre, bypasser chaque
insert, modifier son ordre puis Annuler/Rétablir. Créer une piste Audio vide et
« Ajouter WAV » ; déplacer le clip sur cette piste ou « Isoler ce sample » avant
une saturation de contenus chevauchants. Les instruments vides se créent avec
« + Synthé » puis « + Pattern », édité dans Piano/Pas/Liste. Sauver puis réouvrir.

Fichiers issus du même moteur : compare-dry.wav, compare-filtre.wav,
compare-saturation.wav, compare-delay.wav, effects-mix.wav. La comparaison sèche
et les effets isolés utilisent exactement le même gainpiste0,65 et les mêmes
pistes ; demo-mix.wav est la source du parcours historique avec gainpiste1.
Delay/filter ont des queues supplémentaires, plafonnées10s globales ; ce cap
peut tronquer la queue d'un delaylong avec grandfeedback. Pour recréer le tout :
`cargo run --locked -p studio-render -- effects-demo NOUVEAU_DOSSIER`.

Sources immuables dans media/,  previous.json
conserve le projet sec avant insertion. Écoute et latence physique se qualifient
sur le poste ; les assertions offline vérifient signal, peak et fichiers.
