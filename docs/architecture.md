# Architecture

L'objectif est la latence la plus faible possible entre ce qui s'affiche sur le Mac et ce que tu vois sur le PC, et entre ton geste et sa réaction sur le Mac. Chaque étape est réglée pour **ne jamais attendre** et **ne jamais accumuler** d'images.

```mermaid
sequenceDiagram
    participant SCK as ScreenCaptureKit
    participant VT as VideoToolbox
    participant A as Agent (TCP 127.0.0.1)
    participant S as Tunnel SSH
    participant N as Client : réseau + décodage
    participant R as Client : rendu GPU
    SCK->>VT: image NV12 (seulement si l'écran a changé)
    VT->>A: H.264 (AVCC)
    A->>S: message VIDEO (Annex-B)
    S->>N: 
    N->>N: openh264, sans délai
    N->>R: dernière image (les anciennes sont écrasées)
    R->>R: conversion YUV → RGB dans un shader
    Note over N,A: souris / clavier / ping dans l'autre sens
```

## Agent macOS (`agent/main.swift`)

Tout tourne sur une seule file d'exécution série (`DispatchQueue`, priorité *user interactive*), sauf l'encodage matériel.

### Capture : ScreenCaptureKit

- Écran principal, à sa résolution réelle en pixels (2560×1440 ici).
- Format **NV12** (`420YpCbCr8BiPlanarVideoRange`) : c'est le format natif de l'encodeur, aucune conversion n'est faite.
- 60 images/s maximum, curseur inclus dans l'image.
- ScreenCaptureKit ne livre une image que si l'écran a changé : un bureau immobile ne coûte presque rien.

### Encodage : VideoToolbox

| Réglage | Valeur | Pourquoi |
|---|---|---|
| Codec | H.264, profil *Constrained Baseline* | pas d'images B ni de CABAC : décodage simple et immédiat sur le PC |
| Spécification | `EnableLowLatencyRateControl` | mode faible latence de la puce Apple : une image entre, une image sort |
| `RealTime` | oui | priorité au temps réel |
| `AllowFrameReordering` | non | aucune image retenue pour être réordonnée |
| Débit | 20 Mb/s par défaut | |
| Image clé | à la demande, et au moins toutes les 30 s | |

La sortie AVCC de VideoToolbox est convertie en **Annex-B** (codes de départ `00 00 00 01`), avec les paramètres SPS et PPS ajoutés devant chaque image clé.

### Contrôle de flux

L'agent compte les messages remis au réseau mais pas encore absorbés par TCP. **Au-delà de 2**, il jette les images au lieu de les mettre en file : une file d'attente, c'est de la latence. Comme une image jetée casse la chaîne de références H.264, l'image suivante envoyée est forcée en image clé.

Le client peut aussi demander une image clé (après une erreur de décodage). L'agent réencode alors immédiatement la dernière image capturée, même si l'écran est immobile.

### Entrées : CGEvent

Les événements reçus du client sont rejoués au niveau HID (`cghidEventTap`), comme s'ils venaient d'un vrai clavier et d'une vraie souris :

- position de souris normalisée (0 à 1) convertie en coordonnées de l'écran capturé ;
- glisser (`…MouseDragged`) quand un bouton est enfoncé ;
- nombre de clics calculé par l'agent (moins de 0,4 s et moins de 5 points d'écart) pour que le double-clic fonctionne ;
- touches de modification (`Cmd`, `Maj`, `Option`, `Ctrl`) suivies par l'agent, envoyées comme `flagsChanged` et appliquées à chaque événement ;
- tout est relâché si le client se déconnecte.

### Réseau

`Network.framework`, TCP avec `noDelay` (pas d'algorithme de Nagle). L'écoute se fait par défaut **uniquement sur `127.0.0.1`** : la seule façon d'arriver jusqu'à l'agent est le tunnel SSH. Un seul client à la fois : un nouveau remplace l'ancien.

### Autorisations

Au démarrage, l'agent vérifie ses deux autorisations sans afficher de fenêtre. S'il en manque une, il la demande **une seule fois**, puis attend au lieu de quitter. En quittant, il serait relancé par `launchd` toutes les 10 secondes et redemanderait à chaque fois.

## Client Windows (`client/`)

Trois fils d'exécution :

| Fil | Rôle |
|---|---|
| principal (`winit`) | fenêtre, entrées, rendu GPU |
| `net` | tunnel SSH, lecture du flux, décodage |
| ping | envoie un `PING` toutes les 500 ms pour mesurer l'aller-retour |

### Tunnel SSH (`tunnel.rs`)

Le client lance le `ssh.exe` de Windows :

```
ssh -N -o BatchMode=yes -o ExitOnForwardFailure=yes -o ServerAliveInterval=5 \
    -o ServerAliveCountMax=3 -o IPQoS=lowdelay -L 127.0.0.1:<port libre>:127.0.0.1:7878 mac-mini
```

Il utilise donc la configuration et les clés SSH existantes. Le processus `ssh` est placé dans un *Job Object* Windows marqué « tuer à la fermeture » : il disparaît avec le client, même si celui-ci plante.

### Décodage (`net.rs`)

`openh264` en mode `DecodeFrameNoDelay` : chaque image est rendue dès qu'elle est décodée, sans tampon de réordonnancement. L'image décodée est copiée dans un **emplacement unique partagé** : si le rendu n'a pas encore affiché la précédente, elle est simplement écrasée. Le rendu affiche donc toujours la plus récente.

### Rendu (`main.rs`)

- `wgpu` (Direct3D 12 ou Vulkan) : les plans Y, U et V sont envoyés comme trois textures, et la conversion **YUV → RGB** (BT.709, plage limitée) se fait dans un shader.
- Mode de présentation **Mailbox** (sinon *Immediate*, sinon *Fifo*), avec une latence maximale d'une image : pas de blocage sur la synchronisation verticale.
- Mise à l'échelle et bandes noires faites par le GPU.
- Le rendu n'a lieu que lorsqu'une nouvelle image arrive ou que la fenêtre change.

### Entrées (`main.rs`, `keymap.rs`)

Les positions de souris sont converties en coordonnées normalisées dans la zone vidéo (bandes noires exclues). Les touches sont traduites par **position physique** (`winit::KeyCode`) vers les codes de touche virtuels du Mac (`kVK_*`).

## Ce qui reste à gagner

| Piste | Gain attendu |
|---|---|
| Mac en Ethernet | supprime les pics de latence du Wi-Fi : de loin le plus important |
| Décodage matériel (Media Foundation / D3D11) | quelques ms par image, moins de charge processeur |
| Transport UDP / QUIC | plus de blocage TCP quand un paquet est perdu |
| Débit adaptatif | moins d'images jetées au démarrage et sur réseau lent |
