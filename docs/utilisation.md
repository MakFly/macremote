# Utilisation

## Lancer le client

```
macremote-client [--snapshot image.png] [hôte-ssh | --direct hôte[:port]]
```

| Commande | Effet |
|---|---|
| `macremote-client` | tunnel SSH vers l'hôte `mac-mini` de `~/.ssh/config` |
| `macremote-client mon-mac` | tunnel SSH vers un autre hôte SSH |
| `macremote-client --direct 192.168.1.20` | connexion directe sans SSH, port 7878 (l'agent doit avoir été lancé avec `--listen-any`) |
| `macremote-client --snapshot ecran.png` | enregistre une image de l'écran du Mac puis quitte (débogage) |

Le client ouvre le tunnel lui-même (`ssh -N -L`), le rouvre s'il tombe, et le ferme quand la fenêtre se ferme, même en cas de plantage. Il se reconnecte automatiquement si la connexion à l'agent est coupée.

## La fenêtre

La barre de titre affiche, chaque seconde :

```
Mac mini — connecté · 2560×1440 · 57 img/s · 3.3 Mb/s · décodage 3.9 ms · RTT 17.9 ms
```

| Champ | Signification |
|---|---|
| `img/s` | images reçues et décodées. **0 est normal quand l'écran du Mac est immobile** : l'agent n'envoie une image que si quelque chose change. |
| `Mb/s` | débit vidéo |
| `décodage` | temps moyen de décodage d'une image sur le PC |
| `RTT` | aller-retour réseau mesuré toutes les 500 ms (PC → Mac → PC) |

L'image garde les proportions de l'écran du Mac, avec des bandes noires si la fenêtre n'a pas le même format.

## Souris et clavier

Les entrées sont envoyées au Mac tant que la fenêtre a le focus. Si elle le perd, toutes les touches et tous les boutons encore enfoncés sont relâchés sur le Mac, pour éviter les touches bloquées.

| Sur le PC | Sur le Mac |
|---|---|
| `Ctrl` | `Cmd` (donc `Ctrl`+`C` fait `Cmd`+`C`) |
| touche `Windows` | `Ctrl` |
| `Alt` / `Alt Gr` | `Option` gauche / droite |
| `Ctrl` + `Alt` + `Entrée` | rien : bascule le plein écran du client |
| molette (1 cran) | défilement de 40 pixels |

Les touches sont envoyées **par position physique**, pas par caractère : c'est la disposition de clavier choisie sur le Mac qui décide du caractère tapé. Avec un clavier AZERTY sur le PC et la disposition « Français » sur le Mac, tu tapes ce que tu vois. Sur les claviers ISO, la touche sous `Échap` (`²`) et la touche à gauche du `W` (`<`) sont échangées pour correspondre au Mac.

Le double-clic, le triple-clic et le glisser-déposer sont pris en charge.

**Limites** : `Alt`+`Tab`, la touche `Windows` seule et `Ctrl`+`Alt`+`Suppr` sont interceptés par Windows et n'arrivent pas au Mac.

## Options de l'agent

L'agent se lance normalement comme service (voir [Installation](installation.md)). Pour le lancer à la main avec des options :

```sh
/Applications/MacRemoteAgent.app/Contents/MacOS/macremote-agent [options]
```

| Option | Défaut | Effet |
|---|---|---|
| `--port N` | `7878` | port d'écoute |
| `--bitrate N` | `20` | débit moyen visé, en Mb/s |
| `--fps N` | `60` | images par seconde maximum |
| `--test-pattern` | | envoie une mire animée au lieu de l'écran (aucune autorisation nécessaire) |
| `--listen-any` | | écoute sur tout le réseau au lieu de `127.0.0.1` seulement. **Dangereux : aucune authentification.** |

Pour changer les options du service, ajoute-les dans `ProgramArguments` de `~/Library/LaunchAgents/com.macremote.agent.plist`, puis :

```sh
launchctl bootout gui/$(id -u)/com.macremote.agent
launchctl bootstrap gui/$(id -u) ~/Library/LaunchAgents/com.macremote.agent.plist
```

## Journal de l'agent

```sh
tail -f ~/macremote/agent.log
```

Toutes les 5 secondes pendant une connexion, l'agent écrit une ligne de statistiques :

```
57.8 fps, 6.2 Mb/s, 0 keyframes, 0 dropped
```

Des `dropped` (images jetées) indiquent que le réseau ne suit pas.
