# Installation

MacRemote s'installe en deux parties : l'**agent** sur le Mac (la machine pilotée) et le **client** sur Windows (la machine qui pilote). Les deux communiquent par SSH.

- [1. Prérequis](#1-prérequis)
- [2. Accès SSH du PC vers le Mac](#2-accès-ssh-du-pc-vers-le-mac)
- [3. Agent sur le Mac](#3-agent-sur-le-mac)
- [4. Autorisations macOS](#4-autorisations-macos)
- [5. Client sur Windows](#5-client-sur-windows)
- [6. Vérifier que tout marche](#6-vérifier-que-tout-marche)

## 1. Prérequis

| Machine | Nécessaire |
|---|---|
| Mac | macOS 14 ou plus récent, Apple Silicon recommandé, outils en ligne de commande Xcode (`xcode-select --install`, fournit `swiftc`) |
| Windows | Windows 10/11, client OpenSSH (inclus dans Windows), une carte graphique compatible DirectX 12 ou Vulkan |
| Pour compiler le client | [Rust](https://rustup.rs) (stable) et les *Build Tools* de Visual Studio avec le SDK Windows |

## 2. Accès SSH du PC vers le Mac

Le client passe par le SSH de Windows, **sans mot de passe** (mode `BatchMode`) : il faut une connexion par clé.

1. Sur le Mac : *Réglages Système → Général → Partage → Session à distance* : activé.
2. Sur le PC, crée une clé si tu n'en as pas :
   ```powershell
   ssh-keygen -t ed25519
   ```
3. Copie la clé publique (`%USERPROFILE%\.ssh\id_ed25519.pub`) dans `~/.ssh/authorized_keys` sur le Mac.
4. Ajoute un alias dans `%USERPROFILE%\.ssh\config` :
   ```
   Host mac-mini
       HostName <adresse-ip-du-mac>
       User <utilisateur-du-mac>
       IdentityFile ~/.ssh/id_ed25519
   ```
5. Vérifie que la connexion se fait sans rien demander :
   ```powershell
   ssh -o BatchMode=yes mac-mini "echo ok"
   ```

`mac-mini` est l'hôte utilisé par défaut par le client. Tu peux choisir un autre nom et le passer en argument.

## 3. Agent sur le Mac

Copie sur le Mac le dossier `agent/`, et le dossier `assets/icons/AppIcon.iconset` à côté (facultatif, pour l'icône). Par exemple depuis le PC :

```powershell
ssh mac-mini "mkdir -p ~/macremote"
scp agent/main.swift agent/build.sh agent/install.sh agent/setup-signing.sh mac-mini:macremote/
scp -r assets/icons/AppIcon.iconset mac-mini:macremote/
```

Puis sur le Mac (ou via `ssh mac-mini`) :

```sh
cd ~/macremote
sh setup-signing.sh   # une seule fois
sh install.sh
```

**`setup-signing.sh`** crée un certificat de signature auto-signé « MacRemote Signing », rangé dans un trousseau dédié (`~/macremote/signing/`) avec un mot de passe aléatoire. Ton trousseau de session et ton mot de passe ne sont jamais utilisés. Le message `CSSMERR_TP_NOT_TRUSTED` qu'il affiche est normal.

**`install.sh`** :
1. compile l'agent et construit `MacRemoteAgent.app` (via `build.sh`), signé avec ce certificat ;
2. l'installe dans `/Applications` ;
3. crée le service de session `~/Library/LaunchAgents/com.macremote.agent.plist` : l'agent démarre à l'ouverture de ta session et redémarre s'il s'arrête ;
4. démarre (ou redémarre) l'agent et affiche la fin de son journal (`~/macremote/agent.log`).

Tu peux relancer `install.sh` après chaque modification : il remplace l'app et redémarre l'agent.

> **Pourquoi une vraie app, dans /Applications, avec un certificat ?**
> macOS n'accepte de donner l'autorisation de piloter le Mac qu'à une application (`.app`) placée dans le dossier Applications. Et il lie chaque autorisation à la signature de l'app : avec une signature « ad hoc », chaque recompilation ressemble à une nouvelle app et tout est à redonner. Avec le certificat stable, les autorisations survivent aux recompilations.

## 4. Autorisations macOS

À faire **une seule fois, devant le Mac** : un programme ne peut pas s'accorder lui-même le droit de contrôler le Mac, et MacRemote ne peut pas cliquer à ta place tant que ce droit n'est pas donné.

Dans *Réglages Système → Confidentialité et sécurité* :

1. **Enregistrement de l'écran et audio système** : au premier démarrage, l'agent affiche la demande une seule fois. Accepte-la, ou active *MacRemote Agent* dans la liste. Ensuite, redémarre l'agent une fois (`sh install.sh`, ou `launchctl kickstart -k gui/$(id -u)/com.macremote.agent`) : un programme déjà lancé ne voit pas cette autorisation.
2. **Ignorer les protections du système et des apps** (l'ancienne « Accessibilité » sur macOS 27) : clique sur le petit **+** sous la liste, choisis *Applications → MacRemoteAgent*, puis active l'interrupteur. L'agent la détecte tout seul, sans redémarrage.

Le journal de l'agent confirme les deux :

```
accessibility: granted (remote control enabled)
capture started: display 3, 2560x1440
```

En cas de souci : [Dépannage](depannage.md#autorisations-macos).

## 5. Client sur Windows

```powershell
cd client
cargo build --release
```

L'exécutable est `client\target\release\macremote-client.exe`. Il intègre son icône et s'ouvre sans console.

Pour un raccourci sur le Bureau et dans le menu Démarrer :

```powershell
$exe = (Resolve-Path .\target\release\macremote-client.exe).Path
$sh = New-Object -ComObject WScript.Shell
foreach ($dir in @([Environment]::GetFolderPath('Desktop'), (Join-Path ([Environment]::GetFolderPath('StartMenu')) 'Programs'))) {
  $lnk = $sh.CreateShortcut((Join-Path $dir 'Mac mini.lnk'))
  $lnk.TargetPath = $exe
  $lnk.WorkingDirectory = Split-Path $exe
  $lnk.Save()
}
```

> Si la compilation échoue avec `LNK1104` (impossible d'ouvrir le fichier), le chemin du projet est trop long pour l'éditeur de liens de Windows (260 caractères). Compile dans un dossier court : `$env:CARGO_TARGET_DIR = "C:\rt"`.

## 6. Vérifier que tout marche

1. Lance le client : la fenêtre affiche l'écran du Mac, et la barre de titre indique `connecté · 2560×1440 · … img/s`.
2. Bouge la souris dans la fenêtre : le curseur du Mac suit.
3. Sur le Mac, `tail -f ~/macremote/agent.log` montre `client ready: 127.0.0.1:…`. L'adresse `127.0.0.1` confirme que la connexion arrive par le tunnel SSH.
