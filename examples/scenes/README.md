# Démo scènes atomiques 0.19

Le dossier inclut le projet et les médias nécessaires à son ouverture. Pour recréer les exports et comparaisons décrits ci-dessous dans un dossier neuf, lancez `studio-render scenes-demo NOUVEAU_DOSSIER`.

```sh
. scripts/env.sh
cargo xtask run examples/scenes
cargo run --locked -p studio-render -- scenes-demo NOUVEAU_DOSSIER
```

Sources synthétiques originales, trois pistes audio et un synthé, tempo137,125BPM.
Couplet : audio + notes + Stop explicite + cellule vide. Lancer scène, arrêter tous
les clips, reprendre l’Arrangement, annuler un lancement en pause. Delay puis
Reverb sur la batterie ; mêmes devices et routage dans les deux contextes.

`scenes-preview.wav` provient d’un script du vrai moteur : tous les membres du
premier batch changent à Transport21003/Engine21002, puis Stop/Resume globaux.
Quanta137/257 et réouverture bit-identiques, reçus dans scenes-evidence.json.
`scenes-arrangement.wav` est le rendu du document durable. Le preview n’est pas
une capture des gestes ; le rendu utilisateur reste celui de l’Arrangement.
Les médias et sources sont immuables. Aucune qualification de l’écoute matérielle.
