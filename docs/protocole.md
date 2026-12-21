# Protocole

Le client et l'agent échangent des messages sur une seule connexion TCP (à travers le tunnel SSH). Tous les entiers et nombres à virgule sont en **petit-boutiste** (*little-endian*).

## Format d'un message

```
┌──────────┬──────────────┬─────────────────────┐
│ type: u8 │ longueur: u32 │ données (longueur)  │
└──────────┴──────────────┴─────────────────────┘
```

## Mac → PC

| Type | Nom | Données |
|---|---|---|
| `1` | `VIDEO` | `u64` heure de capture (µs, horloge du Mac) · `u8` drapeaux (bit 0 = image clé) · H.264 Annex-B |
| `2` | `INFO` | `u32` largeur · `u32` hauteur de l'écran capturé (envoyé à la connexion) |
| `3` | `PONG` | copie exacte des données du `PING` reçu |

Une image clé `VIDEO` contient les unités SPS et PPS suivies de l'image. Une image suivante ne contient que l'image.

## PC → Mac

| Type | Nom | Données |
|---|---|---|
| `10` | `PING` | `u64` heure d'envoi (µs, horloge du PC) |
| `11` | `KEYFRAME_REQUEST` | aucune |
| `20` | `MOUSE_MOVE` | `f32` x · `f32` y, normalisés de 0 à 1 sur l'écran capturé |
| `21` | `MOUSE_BUTTON` | `u8` bouton (0 gauche, 1 droit, 2 milieu) · `u8` appuyé (1) ou relâché (0) |
| `22` | `SCROLL` | `f32` dx · `f32` dy en pixels, dy positif = défiler vers le haut |
| `23` | `KEY` | `u16` code de touche virtuel Mac (`kVK_*`) · `u8` état (0 relâché, 1 appuyé, 2 répétition) |

## Déroulement d'une connexion

```mermaid
sequenceDiagram
    participant C as Client
    participant A as Agent
    C->>A: connexion TCP (via le tunnel SSH)
    A->>C: INFO (2560×1440)
    A->>C: VIDEO (image clé)
    loop tant que l'écran change
        A->>C: VIDEO
    end
    loop toutes les 500 ms
        C->>A: PING
        A->>C: PONG
    end
    C->>A: MOUSE_MOVE / MOUSE_BUTTON / SCROLL / KEY
    opt erreur de décodage
        C->>A: KEYFRAME_REQUEST
        A->>C: VIDEO (image clé)
    end
```

## Règles

- À chaque nouvelle connexion, l'agent envoie `INFO`, puis une image clé.
- Un message de plus de 1 Mo envoyé à l'agent ferme la connexion. Côté client, la limite est de 64 Mo.
- Le client limite les `KEYFRAME_REQUEST` à un toutes les 250 ms.
- L'aller-retour est calculé par le client avec sa propre horloge : les horloges des deux machines n'ont pas besoin d'être synchronisées.
- Le protocole ne contient ni authentification ni chiffrement : c'est le rôle du tunnel SSH. N'expose pas l'agent sur le réseau (`--listen-any`) sans raison.
