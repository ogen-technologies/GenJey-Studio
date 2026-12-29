# Contribuer à GenJey Studio

Les retours de musiciens, les tests de matériel, les correctifs et les améliorations de documentation sont les bienvenus en français ou en anglais. Commencez par le [guide de montage](docs/product/QUICK_START.md) ou les [critères de la version 1.0](docs/product/V1_RELEASE_GATES.md).

## Signaler un problème

Cherchez d’abord dans les [tickets existants](https://github.com/ogen-technologies/GenJey-Studio/issues). Indiquez la version affichée par le logo, la distribution, Wayland ou X11, le serveur audio et les étapes depuis un projet neuf. Précisez le résultat attendu et le résultat observé. Pour un problème de son, ajoutez si possible la fréquence d’échantillonnage et la taille de bloc.

Reproduisez avec une [démo synthétique](docs/product/REFERENCE.md#essayer-les-démos). Masquez les noms de pistes confidentiels, les chemins personnels, adresses et identifiants. Pour une vulnérabilité ou une fuite de données, consultez [SECURITY.md](SECURITY.md) avant toute publication.

## Proposer une modification

1. Créez une branche depuis la branche principale de votre copie. Pour un changement important du format de projet ou du moteur, décrivez d’abord le cas musical et l’impact attendu.
2. Suivez le [guide de compilation](BUILDING.md). Limitez chaque proposition à un comportement identifiable. Ajoutez un test de régression ou une procédure reproductible.
3. Vérifiez le formatage et les tests pertinents. Indiquez dans la demande de fusion les commandes exécutées, la plateforme, les résultats et les essais restant à faire.
4. Si l’interface change, incluez une capture anonymisée, vérifiez l’utilisation au clavier et essayez une fenêtre de 1 280 × 720. Pour un changement sonore, indiquez le signal d’essai, la fréquence, le niveau et la méthode de comparaison.

## Repères dans le code

| Zone | Responsabilité |
|---|---|
| `crates/domain` et `crates/application` | Modèle musical, commandes, validation et annulation |
| `crates/audio-engine`, `crates/dsp` et `crates/realtime-contracts` | Traitement audio et échanges temps réel |
| `crates/graph-compiler`, `crates/project-worker` et `crates/project-store` | Préparation hors temps réel, médias, migrations et sauvegarde |
| `apps/desktop`, `crates/ui-model` et `ui/qml` | Session, projections et interface |
| `apps/render`, `xtask`, `scripts` et `packaging/ubuntu` | Rendu, vérification et distribution |

Le contrôleur Rust valide les éditions. Les originaux restent immuables. Dans le callback audio, évitez Qt, l’accès disque, les verrous, les allocations et la dernière libération d’un objet alloué. Une migration protège l’ancien projet et se teste sur une copie. Voir les [frontières d’exécution](docs/architecture/EXECUTION.md).

```sh
cargo fmt --all -- --check
cargo test --locked -p studio-domain
cargo xtask verify --profile core
cargo xtask verify --profile desktop-offscreen --release
```

Adaptez la cible du test au composant touché. Les profils matériel et interface réelle se lancent séparément. N’ajoutez pas de projets privés, de caches, de binaires de compilation ou de fichiers volumineux à votre proposition.

## Droits et dépendances

En proposant du code ou de la documentation pour le programme, vous acceptez leur diffusion sous [GNU GPL version 3 uniquement](LICENSE). Vous conservez vos droits d’auteur. Signalez tout contenu tiers, sa provenance, son texte de licence et les modifications apportées. Seuls des médias dont la redistribution est autorisée peuvent rejoindre les exemples. Voir les [exceptions existantes](NOTICE).

Pour une nouvelle dépendance, examinez les licences, la compatibilité avec la GPL v3 et la charge audio. Mettez à jour `Cargo.lock` de façon ciblée, exécutez `cargo fetch --locked` puis `python3 scripts/licenses.py` et relisez les changements de notices.

## Échanges

Le [code de conduite](CODE_OF_CONDUCT.md) précise les règles d’échange, le respect de la vie privée et les moyens de signaler un incident.
