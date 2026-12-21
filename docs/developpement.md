# Développement

## Organisation du code

| Fichier | Contenu |
|---|---|
| `agent/main.swift` | tout l'agent : configuration, serveur TCP, encodeur, capture, injection des entrées, mire de test |
| `agent/build.sh` | compile `main.swift` et construit `MacRemoteAgent.app` signée |
| `agent/install.sh` | `build.sh` + installation dans `/Applications` + service de session |
| `agent/setup-signing.sh` | création unique du certificat de signature |
| `client/src/main.rs` | fenêtre, rendu `wgpu`, capture des entrées, arguments |
| `client/src/net.rs` | connexion, protocole, décodage, statistiques, mode `--snapshot` |
| `client/src/tunnel.rs` | lancement et surveillance du tunnel SSH |
| `client/src/keymap.rs` | table touches PC → codes de touche Mac |
| `client/build.rs` | intègre l'icône et les informations de version dans l'exécutable |
| `tools/make-icons/` | génère les icônes depuis `assets/logo.svg` |

## Agent : cycle de modification

Depuis le PC, après avoir modifié `agent/main.swift` :

```powershell
scp agent/main.swift mac-mini:macremote/
ssh mac-mini "cd ~/macremote && sh install.sh"
```

Grâce au certificat stable, **aucune autorisation n'est redemandée** après une recompilation. `install.sh` affiche la fin du journal : vérifie que `capture started` et `accessibility: granted` y figurent.

Pour tester l'encodage et le réseau sans toucher à l'écran ni aux autorisations :

```sh
/Applications/MacRemoteAgent.app/Contents/MacOS/macremote-agent --test-pattern --port 7879
```

Le code est compilé en mode Swift 5 (`-swift-version 5`) pour éviter les vérifications strictes de concurrence de Swift 6 : toute la logique tourne sur une seule file série.

## Client : compiler et lancer

```powershell
cd client
cargo build --release
.\target\release\macremote-client.exe
```

En mode *release*, l'exécutable est une application fenêtrée : il n'ouvre pas de console et ses messages (`eprintln!`) ne s'affichent pas. Pour les voir, lance la version de débogage (`cargo run`) ou redirige la sortie d'erreur :

```powershell
.\target\release\macremote-client.exe 2> client.log
```

### Tester sans fenêtre

```powershell
.\target\release\macremote-client.exe --snapshot ecran.png
```

Ouvre le tunnel, attend la première image, l'enregistre en PNG et quitte. Pratique pour vérifier toute la chaîne depuis un script.

### Tester une entrée

Pour vérifier que l'injection fonctionne, depuis le Mac (port local) :

```python
import socket, struct, time
s = socket.create_connection(("127.0.0.1", 7878))
s.sendall(struct.pack("<BI", 20, 8) + struct.pack("<ff", 0.25, 0.25))  # MOUSE_MOVE
time.sleep(0.5)
```

Le curseur doit aller au quart de l'écran. Attention : cette connexion remplace celle du client ouvert, qui se reconnecte tout seul.

## Icônes

Le logo source est `assets/logo.svg` (1024×1024). Après l'avoir modifié, régénère tout depuis la racine du projet :

```powershell
cargo run --release --manifest-path tools/make-icons/Cargo.toml
```

| Sortie | Utilisation |
|---|---|
| `assets/icons/png/icon-<taille>.png` | README, icône de la fenêtre (64 px, intégrée à la compilation) |
| `assets/icons/macremote.ico` | icône de `macremote-client.exe` |
| `assets/icons/AppIcon.iconset/` | converti en `AppIcon.icns` par `build.sh` sur le Mac (`iconutil`) |

Ensuite, recompile le client et relance `install.sh` sur le Mac (avec le nouvel `AppIcon.iconset`).

## Conventions

- Fins de ligne **Unix** (`LF`) pour les scripts `.sh` : avec `CRLF`, `sh` refuse de les exécuter.
- Les commentaires du code sont en anglais, la documentation en français.
- Le protocole est décrit dans [protocole.md](protocole.md) **et** en tête de `agent/main.swift` : garde les deux à jour.
