<p align="center">
  <img src="assets/icons/png/icon-256.png" width="128" height="128" alt="Logo MacRemote">
</p>

<h1 align="center">MacRemote</h1>

<p align="center">
  <strong>Bureau à distance à très faible latence : pilote ton Mac depuis Windows, en 1440p à 60 images/s, à travers SSH.</strong>
</p>

<p align="center">
  <img alt="Hôte" src="https://img.shields.io/badge/h%C3%B4te-macOS%2014%2B-111?logo=apple">
  <img alt="Client" src="https://img.shields.io/badge/client-Windows-0078D4?logo=windows">
  <img alt="Agent" src="https://img.shields.io/badge/agent-Swift-F05138?logo=swift&logoColor=white">
  <img alt="Client" src="https://img.shields.io/badge/client-Rust-000?logo=rust">
  <img alt="Transport" src="https://img.shields.io/badge/transport-SSH-4EAA25?logo=gnubash&logoColor=white">
</p>

---

MacRemote est composé de deux programmes :

- **un agent macOS** (Swift) qui capture l'écran, l'encode en H.264 avec la puce du Mac et rejoue la souris et le clavier ;
- **un client Windows natif** (Rust) qui décode, affiche par la carte graphique et renvoie la souris et le clavier.

Ils communiquent par un tunnel SSH que le client ouvre tout seul : l'agent n'est joignable que depuis le Mac lui-même, et seul quelqu'un qui possède ta clé SSH peut s'y connecter.

## Points forts

- **Latence minimale à chaque étape** : capture uniquement quand l'écran change, encodeur matériel en mode faible latence sans images B, décodage sans aucune image en attente, affichage GPU sans attendre la synchronisation verticale.
- **Pas de retard qui s'accumule** : si le réseau sature, l'agent jette des images au lieu de les mettre en file d'attente.
- **Sécurisé par SSH** : aucun port ouvert sur le réseau, authentification et chiffrement assurés par ta clé SSH existante.
- **Contrôle complet** : souris, double-clic, glisser-déposer, molette, clavier avec raccourcis (Ctrl → Cmd).
- **En un clic** : un raccourci sur Windows, un service qui démarre tout seul à l'ouverture de la session sur le Mac.
- **Autorisations macOS données une seule fois** : l'agent est signé avec un certificat stable, elles survivent aux recompilations.

## Comment ça marche

```mermaid
flowchart TB
    subgraph Mac["Mac : agent Swift"]
        direction LR
        SCK["ScreenCaptureKit<br/>capture NV12"] --> VT["VideoToolbox<br/>H.264 matériel"] --> SRV["Serveur TCP<br/>127.0.0.1:7878"] --> INJ["CGEvent<br/>souris + clavier"]
    end
    subgraph PC["Windows : client Rust"]
        direction LR
        WIN["winit<br/>fenêtre + entrées"] --> NET["Réseau"] --> DEC["openh264<br/>décodage sans délai"] --> GPU["wgpu<br/>YUV → RGB"]
    end
    Mac <== "tunnel SSH (ssh -L) : vidéo ↓ · souris et clavier ↑" ==> PC
```

Détails dans [docs/architecture.md](docs/architecture.md).

## Démarrage rapide

**Prérequis** : un Mac sous macOS 14 ou plus récent (testé sur macOS 27, Apple M4 Pro), un PC Windows 10/11, et un accès SSH par clé du PC vers le Mac (« Session à distance » activée sur le Mac).

### 1. Sur le Mac

Copie le dossier `agent/` sur le Mac (et `assets/icons/AppIcon.iconset` pour l'icône), puis :

```sh
sh setup-signing.sh   # une seule fois : certificat de signature stable
sh install.sh         # compile, installe dans /Applications, démarre le service
```

Ensuite, **devant le Mac**, dans *Réglages Système → Confidentialité et sécurité* :

| Autorisation | Sert à | Comment |
|---|---|---|
| **Enregistrement de l'écran et audio système** | la vidéo | accepter la demande qui s'affiche |
| **Ignorer les protections du système et des apps** | la souris et le clavier | **+** → *Applications* → *MacRemoteAgent* |

> Sur macOS 27, l'ancienne autorisation « Accessibilité » s'appelle **« Ignorer les protections du système et des apps »**.

### 2. Sur Windows

```powershell
cd client
cargo build --release
.\target\release\macremote-client.exe          # tunnel SSH vers l'hôte « mac-mini » de ~/.ssh/config
.\target\release\macremote-client.exe mon-mac  # ou un autre hôte SSH
```

Installation complète, configuration SSH et raccourcis : [docs/installation.md](docs/installation.md).

## Utilisation

| Action | Raccourci |
|---|---|
| Plein écran | `Ctrl` + `Alt` + `Entrée` (reste sur le PC) |
| Cmd sur le Mac | `Ctrl` |
| Ctrl sur le Mac | touche `Windows` |
| Option sur le Mac | `Alt` |

La barre de titre affiche en continu les images par seconde, le débit, le temps de décodage et l'aller-retour réseau. Toutes les options : [docs/utilisation.md](docs/utilisation.md).

## Performances mesurées

Mac mini M4 Pro **en Wi-Fi**, écran 2560×1440 → PC avec RTX 4070 Ti SUPER, réseau local, à travers le tunnel SSH :

| Mesure | Valeur |
|---|---|
| Images par seconde (écran en mouvement) | 50 à 57 (60 avec la mire de test) |
| Décodage sur le PC | 2,6 à 7 ms par image |
| Aller-retour réseau | 5 à 18 ms en général, pics jusqu'à ~80 ms (Wi-Fi) |
| Débit en usage bureautique | 1 à 9 Mb/s |

Brancher le Mac en **Ethernet** est le gain le plus important : le Wi-Fi est responsable des pics de latence.

## Structure du projet

```
macremote/
├── agent/                 Agent macOS (Swift)
│   ├── main.swift         capture, encodage, serveur, injection des entrées
│   ├── build.sh           construit et signe MacRemoteAgent.app
│   ├── install.sh         installe dans /Applications + service de session
│   └── setup-signing.sh   crée le certificat de signature stable (une fois)
├── client/                Client Windows (Rust)
│   └── src/
│       ├── main.rs        fenêtre, rendu GPU, capture des entrées
│       ├── net.rs         réseau, décodage, statistiques
│       ├── tunnel.rs      tunnel SSH automatique
│       └── keymap.rs      touches PC → codes de touche Mac
├── assets/                Logo (SVG) et icônes générées (PNG, ICO, iconset)
├── tools/make-icons/      Génère toutes les icônes à partir de assets/logo.svg
└── docs/                  Documentation
```

## Documentation

- [Installation](docs/installation.md) : Mac, Windows, SSH, autorisations
- [Utilisation](docs/utilisation.md) : options, clavier, capture d'écran de débogage
- [Architecture](docs/architecture.md) : la chaîne vidéo et les choix de latence
- [Protocole](docs/protocole.md) : format des messages entre le client et l'agent
- [Dépannage](docs/depannage.md) : autorisations macOS, journaux, problèmes connus
- [Développement](docs/developpement.md) : compiler, déployer, régénérer les icônes

## Limites connues

- **Un seul client à la fois** : une nouvelle connexion remplace la précédente.
- **Écran verrouillé** : macOS bloque en général les frappes simulées sur l'écran de verrouillage, donc impossible d'y taper le mot de passe à distance (non testé).
- **Après un redémarrage du Mac** avec FileVault, la session doit être ouverte une fois devant le Mac pour que l'agent démarre.
- **Raccourcis réservés par Windows** (`Alt`+`Tab`, touche `Windows` seule…) : ils restent sur le PC.
- Pas encore de son ni de presse-papier partagé.

## Feuille de route

- [ ] Décodage matériel sur Windows (Media Foundation / D3D11)
- [ ] Transport UDP (QUIC) pour encaisser les pertes sans latence
- [ ] Débit adaptatif et démarrage plus doux sur réseau lent
- [ ] Presse-papier partagé, son
- [ ] Capture des raccourcis système Windows (crochet clavier bas niveau)
- [ ] Choix de l'écran sur un Mac à plusieurs moniteurs

## Licence

Aucune licence n'a encore été choisie : tous droits réservés par défaut.
