# Signaler une vulnérabilité

Les correctifs sont préparés sur la branche principale. Pour la version 1.0.0, indiquez la version exacte du paquet ou le commit concerné. Aucune durée de support des versions antérieures n’est garantie.

## Signalement confidentiel

Si le dépôt propose **Security → Report a vulnerability**, utilisez le [formulaire privé GitHub](https://github.com/ogen-technologies/GenJey-Studio/security/advisories/new). Si cette fonction est indisponible, demandez l’ouverture d’un canal privé au responsable du dépôt dans un ticket intitulé « Demande de contact confidentiel ». Ne publiez aucun détail technique du problème dans ce ticket. Attendez la confirmation du canal privé.

Dans le signalement privé, précisez le composant, la version, les prérequis, l’impact constaté et une reproduction minimale avec des données synthétiques. Masquez vos identifiants, les chemins de votre dossier personnel et les noms de vos clients. Conservez les fichiers originaux de travail hors des échanges.

Utilisez les [tickets ordinaires](https://github.com/ogen-technologies/GenJey-Studio/issues) pour un problème de montage ou une demande de fonctionnalité sans conséquence de sécurité.

## Vérification d’une distribution

Le fichier `genjey-studio-VERSION.sha256` permet de contrôler les octets reçus. Une somme téléchargée au même endroit que le paquet ne garantit pas l’identité de son éditeur. Utilisez une source de confiance et ouvrez une copie de vos projets importants pendant les essais.
