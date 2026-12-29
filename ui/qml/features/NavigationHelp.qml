pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import "../components" as Ui

Dialog {
    id: root
    objectName: "navigationHelp"
    required property var tokens
    title: "Gestes et raccourcis"
    modal: true
    focus: true
    anchors.centerIn: parent
    width: Math.min(780, parent.width - 32)
    height: Math.min(582, parent.height - 32)
    padding: 18
    header: null
    footer: null
    background: Rectangle {
        color: root.tokens.panel
        radius: 8
        border.color: root.tokens.border
    }
    readonly property var topics: ["Tout", "Montage", "Navigation", "Mixage", "Projet"]
    property int topic: 0
    readonly property var actions: [
        [1, "Espace", "Lire au curseur ou arrêter et revenir au départ. En préécoute, piloter le lecteur actif."],
        [1, "S", "Couper au curseur. Dans le détail audio, pointez l’endroit à couper."],
        [1, "B", "Activer les ciseaux pour découper d’un clic dans l’arrangement."],
        [1, "Glisser", "Sélectionner plusieurs clips depuis une zone vide. Ctrl+clic ajoute ou retire un clip."],
        [1, "Ctrl+A", "Sélectionner tous les clips de l’arrangement."],
        [1, "Ctrl+D", "Dupliquer la sélection à la suite. Ctrl+glisser le centre d’un clip crée une copie."],
        [1, "Ctrl+C  /  X  /  V", "Copier, couper ou coller à la tête de lecture en conservant les écarts entre les clips."],
        [1, "Alt+←  /  →", "Décaler d’un pas de grille ou de 10 ms en placement libre."],
        [1, "G", "Activer la grille. Maintenir Maj pendant un déplacement pour la suspendre."],
        [1, "Glisser un bord", "Rogner le clip. Glisser un coin supérieur pour créer un fondu."],
        [1, "Enchaîner", "Sélectionner le second clip puis choisir le premier et la durée du fondu croisé."],
        [1, "Synchroniser", "Caler deux titres et écouter le résultat en boucle avant validation."],
        [1, "Détail audio", "Glisser sur l’onde du bas pour garder, retirer ou détacher une plage. Détail zoome sur les échantillons."],
        [1, "Ctrl+L", "Boucler la plage ou le clip sur la sortie audio active."],
        [1, "Échap", "Annuler le geste, quitter les ciseaux ou revenir au clip principal."],
        [2, "Ctrl+molette", "Zoomer sous le pointeur. Page ↑ et Page ↓ règlent le zoom au clavier."],
        [2, "Maj+molette", "Parcourir le temps. Les flèches déplacent la vue active."],
        [2, "Alt+molette", "Ajuster la hauteur des pistes. Les canaux se séparent quand la place le permet."],
        [2, "Bouton central", "Glisser pour déplacer la vue. La miniature sous les pistes permet le même geste sans déplacer la tête."],
        [2, "Ctrl+Début", "Cadrer tout le projet. Maj+5 cadre la sélection. Double-cliquer sur un clip court pour le cadrer."],
        [2, "F  /  M", "F active le suivi de lecture. M ouvre la liste des repères."],
        [2, "F4", "Agrandir ou restaurer l’arrangement. Dans le mixeur, afficher ou masquer les inserts."],
        [2, "Formes d’onde", "Dans Affichage, régler la hauteur du signal et l’énergie RMS sans modifier le son."],
        [2, "Séparateurs", "Glisser ou utiliser les flèches pour régler les panneaux. Double-clic ou Début rétablit la taille."],
        [3, "F7", "Mastering automatique. Cliquez dans la forme d’onde pour vous déplacer, glissez pour boucler, comparez avec A et B."],
        [3, "F9", "Moniteur du master. Lire le spectre et la sonie, figer les mesures ou vérifier le mix en mono."],
        [3, "F8", "Ouvrir ou ramener Pistes et effets. Glisser sa barre de titre ou ses bords, double-cliquer le titre pour agrandir."],
        [3, "F3", "Afficher la console compacte sous l’arrangement."],
        [3, "Ctrl+F", "Dans le mixeur, rechercher une piste ou un effet. Entrée sélectionne le résultat."],
        [3, "FX  /  F4", "FX sur une tranche affiche ses réglages. F4 dans le mixeur bascule entre les tranches et les inserts."],
        [3, "F5", "Ouvrir l’éditeur de l’effet sélectionné. Les réglages s’appliquent à toute la piste."],
        [3, "EQ paramétrique", "Cliquer dans le graphique pour ajouter jusqu’à 7 points. Glisser pour régler fréquence et gain, molette pour le Q, clic droit pour la forme."],
        [3, "Compresseur", "Glisser les points du seuil et du ratio. Cliquer sur la courbe pour tester un niveau. Le détecteur peut suivre une autre piste."],
        [3, "F6", "Ajouter une chaîne d’effets ou mémoriser les inserts de la piste."],
        [3, "Retirer", "Sélectionner un insert puis utiliser la corbeille Retirer. Ctrl+Z restitue l’effet et sa position."],
        [3, "Isoler + FX", "Déplacer le clip sur une nouvelle piste avec ses effets indépendants."],
        [3, "Relier des pistes", "Router plusieurs pistes vers une tranche commune et traiter leur somme."],
        [3, "Sortie", "Cliquer sur la destination d’une tranche pour régler le routage et les départs auxiliaires."],
        [4, "Ctrl+I", "Importer des WAV, MP3 ou FLAC, un fichier par piste. Déposer sur une piste audio pour viser une position."],
        [4, "Ctrl+S", "Enregistrer le projet, y compris depuis la fenêtre de mixage."],
        [4, "Ctrl+Maj+O", "Retrouver les projets favoris sur cet ordinateur."],
        [4, "Ctrl+E", "Exporter en WAV et choisir la fréquence, la profondeur en bits et la plage de rendu."],
        [4, "Ctrl+Z  /  Ctrl+Maj+Z", "Annuler ou rétablir une modification."],
        [4, "Ctrl+P", "Rechercher puis exécuter une commande."],
        [4, "Ctrl+F", "Rechercher dans la bibliothèque du projet."],
        [4, "Entrée", "Activer le bouton ciblé. Tab et Maj+Tab permettent de naviguer entre les commandes."]
    ]
    function normalize(value) {
        return value.toLowerCase().normalize("NFD").replace(/[\u0300-\u036f]/g, "").trim();
    }
    readonly property var results: {
        const words = normalize(query.text).split(/\s+/);
        return actions.filter(a => (!topic || topic === a[0])
            && words.every(word => normalize(topics[a[0]] + " " + a[1] + " " + a[2]).includes(word)));
    }
    function present(owner, initialTopic) {
        parent = owner;
        query.clear();
        topic = initialTopic;
        open();
        query.forceActiveFocus(Qt.ShortcutFocusReason);
        resultsList.positionViewAtBeginning();
    }
    contentItem: ColumnLayout {
        spacing: 10
        RowLayout {
            Layout.fillWidth: true
            Ui.Icon { name: "keyboard"; color: root.tokens.accent }
            Label {
                text: root.title
                Layout.fillWidth: true
                font.pixelSize: 18
                font.weight: Font.DemiBold
            }
            TrackAction {
                objectName: "closeHelp"
                glyph: "windowClose"
                hint: "Fermer l’aide (Échap)"
                onInvoke: root.close()
            }
        }
        Ui.TextField {
            id: query
            objectName: "helpSearch"
            Layout.fillWidth: true
            Layout.preferredHeight: 36
            placeholderText: root.topic ? "Rechercher dans « " + root.topics[root.topic] + " »…" : "Rechercher une action ou une touche…"
            Accessible.name: placeholderText
            onTextEdited: resultsList.positionViewAtBeginning()
            Keys.onDownPressed: if (resultsList.count) {
                resultsList.forceActiveFocus(Qt.TabFocusReason);
                resultsList.currentIndex = 0;
            }
        }
        RowLayout {
            Layout.fillWidth: true
            Repeater {
                model: root.topics
                delegate: TrackAction {
                    required property int index
                    required property string modelData
                    text: modelData
                    highlighted: root.topic === index
                    Accessible.role: Accessible.PageTab
                    Accessible.selected: highlighted
                    onInvoke: {
                        root.topic = index;
                        resultsList.positionViewAtBeginning();
                    }
                }
            }
            Item { Layout.fillWidth: true }
            Label {
                text: root.results.length + (root.results.length === 1 ? " geste" : " gestes")
                color: root.tokens.muted
            }
        }
        ListView {
            id: resultsList
            objectName: "helpResults"
            Layout.fillWidth: true
            Layout.fillHeight: true
            Layout.minimumHeight: 0
            activeFocusOnTab: count > 0
            clip: true
            spacing: 4
            model: root.results
            boundsBehavior: Flickable.StopAtBounds
            ScrollBar.vertical: Ui.ScrollBar {}
            Keys.onUpPressed: event => {
                if (currentIndex <= 0)
                    query.forceActiveFocus(Qt.BacktabFocusReason);
                else
                    event.accepted = false;
            }
            delegate: Rectangle {
                id: row
                required property var modelData
                width: resultsList.width - 16
                height: Math.max(42, explanation.implicitHeight + 16)
                radius: 4
                color: ListView.isCurrentItem && resultsList.activeFocus ? root.tokens.selection : root.tokens.well
                Accessible.role: Accessible.ListItem
                Accessible.name: modelData[1] + ". " + modelData[2]
                RowLayout {
                    anchors.fill: parent
                    anchors.margins: 8
                    spacing: 10
                    Label {
                        text: row.modelData[1]
                        Layout.preferredWidth: 160
                        font.weight: Font.DemiBold
                        color: root.tokens.accent
                    }
                    Label {
                        id: explanation
                        Layout.fillWidth: true
                        text: row.modelData[2]
                        wrapMode: Text.Wrap
                    }
                }
            }
            Label {
                anchors.centerIn: parent
                visible: !resultsList.count
                text: root.topic ? "Aucun résultat dans cette rubrique. Cliquez sur « Tout » pour élargir la recherche."
                    : "Aucun résultat. Essayez un autre mot ou une touche."
                width: resultsList.width - 32
                horizontalAlignment: Text.AlignHCenter
                wrapMode: Text.Wrap
                color: root.tokens.muted
            }
        }
    }
}
