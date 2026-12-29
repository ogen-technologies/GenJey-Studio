# Préparer une distribution de GenJey Studio

Cette procédure prépare les fichiers pour [GenJey Studio sur GitHub](https://github.com/ogen-technologies/GenJey-Studio). Toutes les opérations restent locales. La construction du paquet et celle du dépôt public ne modifient ni la branche de travail ni ses tags.

## 1. Préparer la révision

- Partir du [SDK de compilation](BUILDING.md) et d’une copie Git. Vérifier `git status --short`. Le script utilise uniquement le commit courant et refuse des modifications suivies en attente.
- Aligner les versions du workspace, de `Cargo.lock`, du champ `Version` du paquet et de la fiche AppStream. Actualiser le [journal](CHANGELOG.md), les guides et les mentions de modification dans [NOTICE](NOTICE).
- Contrôler les droits de redistribution des sources, exemples, polices, illustrations et dépendances. Les notices historiques MIT et les exceptions CC0 doivent rester présentes. Pour Qt, consulter les [conditions des modules Qt 6.10](https://doc.qt.io/qt-6.10/licensing.html) et la [LGPL v3](LICENSES/LGPL-3.0-only.txt).
- Le dépôt de travail contient des comptes rendus, des données de coordination, un document d’origine fourni au projet et des chemins locaux. Les règles [d’export Git](.gitattributes) les écartent de l’archive. Elles ne masquent ni les fichiers suivis ni les anciens commits si vous rendez ce dépôt public. Avant toute ouverture de l’historique, vérifier séparément ses droits et ses données personnelles.

```sh
cargo fetch --locked
cargo fmt --all -- --check
python3 scripts/licenses.py --check
```

Le contrôle compare les licences et versions Cargo, les empreintes des textes conservés et les notices des dépendances verrouillées. Après une évolution volontaire, `python3 scripts/licenses.py` régénère l’inventaire. Examiner les différences et enregistrer les changements avant le conditionnement.

Les avis de la bibliothèque standard viennent du [fichier fourni par Rust](https://github.com/rust-lang/rust/blob/main/COPYRIGHT). À chaque mise à jour de la chaîne, vérifier le nouveau fichier, sa version, sa somme et la copie compressée du paquet.

    gzip -cd LICENSES/rust-1.99.0-library.html.gz | cmp - "$(rustc --print sysroot)/share/doc/rust/COPYRIGHT-library.html"

### Première publication depuis un dépôt de travail privé

Pour la première version uniquement, créez un dépôt public à un seul commit, sans les documents internes ni l’historique de travail. Utilisez un répertoire de sortie neuf. Si vous avez déjà reçu le fichier `.bundle`, passez directement au clonage avec son chemin.

```sh
python3 scripts/release.py --public-bundle --output dist/git
git clone dist/git/genjey-studio-v1.0.0.bundle ../genjey-public
cd ../genjey-public
git fsck --strict
git log -1 --format='%h %an <%ae> %cn <%ce> %s'
git ls-files
git rev-parse main v1.0.0
```

Les deux références doivent désigner le même commit. Le script utilise l’identité locale `GenJey Studio contributors <genjey-studio@localhost>` pour l’auteur et la personne qui enregistre le commit. Les modèles et les contrôles GitHub restent inclus. Inspectez les textes et les illustrations avant de rendre le dépôt accessible. Vérifiez aussi l’identité utilisée pour vos prochains commits avec `git var GIT_AUTHOR_IDENT` et `git var GIT_COMMITTER_IDENT`.

**Construisez la livraison depuis cette copie publique** pour que `SOURCE_REVISION` corresponde au tag. Une copie clonée depuis le fichier a pour origine ce fichier local. Si un dépôt distant contient déjà des commits, examinez son historique et sa visibilité avant toute mise en ligne. Créer un nouveau fichier Git ne retire aucun document ou courriel déjà partagé. Pour les versions suivantes, conservez l’historique public et utilisez le commit de la version visée.

## 2. Produire les fichiers

Pour les sources seules ou pour un essai local complet, choisissez l’une des commandes suivantes. Des sorties distinctes évitent d’écraser une version antérieure.

```sh
python3 scripts/release.py --source-only --output dist/sources
python3 scripts/release.py --verify --output dist/publication
```

La seconde commande lance les profils `core` et `desktop-offscreen` à partir des sources **réextraites** avant de créer le paquet. Sans `--verify`, les vérifications de licence, du contenu du paquet et des exécutables restent actives. Les intermédiaires sont temporaires. Prévoyez plusieurs Gio libres dans `TMPDIR`. Un cache Cargo initialisé suffit à préparer les sources hors ligne avec `CARGO_NET_OFFLINE=true`.

Le script utilise [Cargo vendor](https://doc.rust-lang.org/cargo/commands/cargo-vendor.html) avec le verrou de versions. Il inscrit la révision dans `SOURCE_REVISION`, inclut les sources Rust et leur configuration relative, puis reconstruit avec un répertoire Cargo vide et le mode hors ligne. Les bibliothèques et outils du système restent à fournir séparément. Le marqueur de révision identifie l’origine d’une archive, même si sa copie de travail a ensuite été modifiée.

**Coordonnées du paquet.** La valeur locale `genjey-studio@localhost` garde l’adresse Git privée. Avant une diffusion binaire publique, renseigner `GENJEY_MAINTAINER_EMAIL` avec une adresse de projet autorisée et fonctionnelle, puis produire le paquet dans un répertoire neuf. Cette valeur est visible dans le [champ Maintainer](https://www.debian.org/doc/debian-policy/ch-controlfields.html#maintainer). Elle ne doit contenir aucun secret. Valider aussi les liens du dépôt et le canal de signalement privé.

## 3. Contrôler la livraison

Pour la version stable 1.0.0, contrôler les trois fichiers depuis le dossier de sortie choisi. Avec la commande de vérification ci-dessus, utiliser `cd dist/publication`. La révision inscrite dans `SOURCE_REVISION` doit correspondre au commit associé à `v1.0.0`.

```sh
sha256sum --check genjey-studio-1.0.0.sha256
dpkg-deb --field genjey-studio_1.0.0_amd64.deb Version Maintainer Homepage Depends
dpkg-deb --contents genjey-studio_1.0.0_amd64.deb
tar -xJOf genjey-studio-1.0.0-source.tar.xz genjey-studio-1.0.0/SOURCE_REVISION
```

Vérifier que `/usr/share/doc/genjey-studio/copyright`, `LICENSE`, `NOTICE`, `LICENSES/` et les notices des tiers accompagnent les binaires. Voir les [consignes Debian sur les droits d’auteur](https://www.debian.org/doc/debian-policy/ch-docs.html#copyright-information). Sur une machine de test, vérifier l’installation, la mise à niveau, le lancement, la lecture, les raccourcis, le retrait du paquet et la conservation des projets. Documenter les essais qui restent ouverts.

## 4. Diffuser les sources avec les binaires

Pour la méthode de téléchargement choisie, proposer au même endroit et sans supplément l’archive source correspondant exactement au binaire. Garder les sources accessibles aussi longtemps que le binaire. Voir la [GPL v3, sections 1, 4, 5 et 6(d)](https://spdx.org/licenses/GPL-3.0-only.html) et le [texte intégral livré](LICENSE).

Dans les [versions GitHub](https://github.com/ogen-technologies/GenJey-Studio/releases), joindre à la même version **`genjey-studio_1.0.0_amd64.deb`**, **`genjey-studio-1.0.0-source.tar.xz`** et **`genjey-studio-1.0.0.sha256`**. Indiquer clairement le périmètre validé, le système cible, le commit et les limites connues. Une simple référence à une branche mobile ne désigne pas le code exact du paquet. Si un composant est embarqué ou remplacé à l’avenir, réexaminer ses conditions et les sources correspondantes avant de livrer.
