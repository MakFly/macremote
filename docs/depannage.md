# Dépannage

Commence toujours par le journal de l'agent, sur le Mac :

```sh
tail -n 30 ~/macremote/agent.log
```

## Autorisations macOS

### Je ne trouve pas « Accessibilité »

Sur macOS 27, l'autorisation de piloter le Mac s'appelle **« Ignorer les protections du système et des apps »** (*Réglages Système → Confidentialité et sécurité*). La ligne « Accessibilité » de la colonne de gauche des Réglages sert aux fonctions d'aide (zoom, VoiceOver) : ce n'est pas elle.

Le bouton **+** est très petit, en bas à gauche, sous le texte « Les apps pouvant ignorer les protections… apparaîtront ici ».

### Impossible d'ajouter l'agent à la liste

macOS n'accepte que :
- une **application** (`MacRemoteAgent.app`), pas un programme seul ;
- placée dans **/Applications**.

`install.sh` fait les deux. Choisis bien *Applications → MacRemoteAgent* dans la fenêtre de fichiers.

### L'interrupteur est activé mais rien ne marche

L'autorisation est liée à la **signature** de l'app. Si l'app a été signée autrement depuis (par exemple avant `setup-signing.sh`), l'entrée affichée concerne l'ancienne version et n'a aucun effet. La désactiver puis la réactiver ne suffit pas. Supprime les anciennes entrées :

```sh
tccutil reset ScreenCapture com.macremote.agent
tccutil reset Accessibility com.macremote.agent
```

Puis redémarre l'agent et redonne les deux autorisations ([Installation, étape 4](installation.md#4-autorisations-macos)).

### Vérifier la signature

```sh
codesign -dr - /Applications/MacRemoteAgent.app
```

Résultat attendu, stable d'une compilation à l'autre :

```
designated => identifier "com.macremote.agent" and certificate leaf = H"…"
```

Si tu vois `cdhash H"…"` à la place, l'app est signée « ad hoc » : lance `setup-signing.sh`, puis `install.sh`.

### La capture est accordée mais l'agent dit encore « NOT granted »

Un programme déjà lancé ne voit pas l'autorisation d'enregistrement de l'écran qu'on vient de lui donner. Redémarre l'agent une fois :

```sh
launchctl kickstart -k gui/$(id -u)/com.macremote.agent
```

L'autorisation de contrôle, elle, est détectée sans redémarrage (`accessibility: granted` apparaît dans le journal).

### La demande d'enregistrement de l'écran revient en boucle

Cela arrive si quelque chose redémarre l'agent alors que l'autorisation manque : chaque démarrage refait la demande. L'agent actuel demande une seule fois puis attend. Si ça recommence, arrête le service, donne l'autorisation, puis relance-le :

```sh
launchctl bootout gui/$(id -u)/com.macremote.agent
# donner l'autorisation dans les Réglages
launchctl bootstrap gui/$(id -u) ~/Library/LaunchAgents/com.macremote.agent.plist
```

## Connexion

### Le titre reste sur « connexion à mac-mini via SSH… » ou affiche « déconnecté »

1. Teste SSH seul : `ssh -o BatchMode=yes mac-mini "echo ok"`. S'il demande un mot de passe ou échoue, voir [Installation, étape 2](installation.md#2-accès-ssh-du-pc-vers-le-mac).
2. Vérifie que l'agent écoute, sur le Mac :
   ```sh
   lsof -nP -iTCP:7878 -sTCP:LISTEN
   ```
   Attendu : `TCP 127.0.0.1:7878 (LISTEN)`.
3. Vérifie que le service tourne : `launchctl print gui/$(id -u)/com.macremote.agent | grep state`.

### `fatal: … L'utilisateur a refusé le protocole TCC pour la capture…`

L'autorisation d'enregistrement de l'écran manque : voir ci-dessus.

### Image noire ou figée, `0 img/s`

`0 img/s` est normal si l'écran du Mac ne bouge pas. Bouge quelque chose sur le Mac. Si l'image ne vient jamais, regarde le journal de l'agent (`capture started` doit y figurer).

### La souris ne fait rien

Le journal doit contenir `accessibility: granted`. Sinon, voir [Autorisations macOS](#autorisations-macos).

## Performances

### Latence élevée ou saccades

- Regarde le `RTT` dans la barre de titre. S'il dépasse régulièrement 20 ms sur un réseau local, le Mac est probablement **en Wi-Fi** : branche-le en Ethernet.
- Des `dropped` dans le journal de l'agent signifient que le réseau ne suit pas le débit. Baisse-le (`--bitrate 10`).
- Au moment de la connexion, quelques images jetées et plusieurs images clés sont attendues sur un réseau lent : ça se stabilise en quelques secondes.

## Situations connues

| Situation | Explication |
|---|---|
| Après un redémarrage du Mac, rien ne marche | FileVault : la session doit être ouverte une fois devant le Mac, l'agent démarre à l'ouverture de session |
| Écran du Mac verrouillé | macOS bloque en général les frappes simulées sur l'écran de verrouillage |
| `Alt`+`Tab` agit sur Windows | ces raccourcis sont interceptés par Windows avant le client |
| Une deuxième fenêtre du client coupe la première | un seul client à la fois par agent |

## Compilation

### `LNK1104 : impossible d'ouvrir le fichier …build_script_build….exe`

Le chemin du projet est trop long pour l'éditeur de liens de Windows (260 caractères). Compile dans un dossier court :

```powershell
$env:CARGO_TARGET_DIR = "C:\rt"
cargo build --release
```

### `embed Windows resources (needs the Windows SDK's rc.exe)`

Installe le **SDK Windows** avec les *Build Tools* de Visual Studio.

### `build.sh: set: -: invalid option`

Le script a des fins de ligne Windows. Convertis-le avant de le copier sur le Mac : `sed -i 's/\r$//' agent/*.sh`.
