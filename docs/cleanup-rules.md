# Catalogue détaillé des règles de Nettoyage

Ce catalogue décrit la portée réellement utilisée par Assistools. Les chemins sous `%USERPROFILE%`, `%LOCALAPPDATA%`, `%APPDATA%`, `%PROGRAMDATA%` et `%WINDIR%` sont résolus pour la session concernée; aucun balayage global de volume n'est effectué.

## Coût et ordre de l'analyse

- La Corbeille est mesurée par l'API Shell `SHQueryRecycleBinW`, qui donne le nombre d'éléments et la taille par lecteur sans parcourir `$Recycle.Bin`. Cette mesure légère est affichée dès la découverte et actualisée si l'élément est sélectionné.
- Les chemins de fichiers ne sont parcourus que pour les règles cochées. Les temporaires et petits caches passent avant les journaux, Windows Update et les profils de navigateur.
- Les points de restauration sont revérifiés ensemble une seule fois lorsqu'au moins un point est sélectionné; ils restent sans estimation de taille.
- Les composants système sont dans la dernière catégorie de la page. L'analyse DISM, potentiellement longue, ne démarre qu'après les autres mesures et uniquement si l'utilisateur sélectionne explicitement cette action.
- `FSCTL_ENUM_USN_DATA` énumère des enregistrements MFT sur un volume NTFS; il ne limite pas cette énumération aux chemins de nettoyage. Assistools ne lance donc pas de balayage MFT d'un volume entier pour mesurer une règle ciblée. Le scanner MFT de la page Stockage reste indépendant.

## Protections communes

- L’analyse ne lit pas le contenu des fichiers. Elle relève les métadonnées nécessaires au décompte et à l’estimation logique.
- Les fichiers ordinaires sont les seules cibles supprimées par parcours. Les points de réanalyse, chemins réseau, supports amovibles, fichiers récents, liés physiquement, verrouillés, refusés ou modifiés depuis l’analyse sont conservés.
- Le nettoyage revalide le chemin autorisé, l’identité du fichier, sa taille, son horodatage et son ancienneté juste avant suppression. Pour les navigateurs, l’absence du processus est revérifiée avant chaque suppression.
- À l'ouverture, la page Nettoyage ne lance qu'une détection légère. Son bouton principal analyse uniquement les règles cochées, puis le même bouton lance le nettoyage; toute modification de sélection invalide les mesures et impose une nouvelle analyse.
- La mémoire des candidats est plafonnée à 20 000 fichiers par règle et 80 000 pour le catalogue. Une analyse tronquée bloque le bouton de nettoyage tant que la sélection n’est pas réduite et réanalysée.
- Les octets sont une estimation logique. La taille réellement libérée peut différer avec NTFS, la compression, les fichiers clairsemés et les liens physiques. Les opérations natives sans mesure fiable affichent « Non mesurable ».
- Les échantillons de chemins ne sont affichés que dans la page Nettoyage. Ils ne sont pas ajoutés au journal d’exécution.

## Règles par élément

| ID / option | Détection et emplacement | Valeur initiale | Conséquence, conditions et exclusions |
| --- | --- | --- | --- |
| `temp.user` — temporaires du compte | Chemins Temp résolus par Windows et variantes `TEMP`/`TMP` validées sous le profil; seuls leurs enfants immédiats servent de racines d’analyse. | Cochée | Fichiers âgés d’au moins 48 h. Les tâches des applications recréeront leurs fichiers de travail. Le dossier Assistools et les racines redirigées sont exclus. [TEMP] |
| `temp.windows` — temporaires Windows | Enfants du `%WINDIR%\Temp` du Windows actif. | Cochée | Même délai de 48 h; liens, fichiers récents et cibles sortant du chemin autorisé conservés. [TEMP] |
| `temp.wer-archive` — rapports WER archivés | `%PROGRAMDATA%\Microsoft\Windows\WER\ReportArchive`. | Cochée | Rapports archivés de plus de 30 jours. `ReportQueue` n’est jamais parcouru, car ces rapports attendent encore leur traitement ou leur envoi. [WER] |
| `update.download` — téléchargement Windows Update | `%WINDIR%\SoftwareDistribution\Download`. | Cochée si le cache existe | Fichiers âgés d’au moins 48 h. BITS, le redémarrage en attente et les processus de maintenance sont vérifiés; `wuauserv` et BITS ne sont arrêtés que si nécessaire, puis restaurés à leur état initial. Le cache reste intact si l’état est inconnu. [WU] |
| `update.delivery-optimization` — Delivery Optimization | Cache géré par Windows; emplacement par défaut `%SYSTEMDRIVE%\Windows\ServiceProfiles\NetworkService\AppData\Local\Microsoft\Windows\DeliveryOptimization\Cache`, modifiable par stratégie. Mesure native des tâches par `Get-DeliveryOptimizationStatus`. | Cochée si l’état est vérifié inactif | Le cmdlet Microsoft `Delete-DeliveryOptimizationCache -Force` supprime les fichiers éligibles; `-IncludePinnedFiles` n’est jamais passé. Les états `Downloading`, `Caching`, `Paused` et toute valeur inconnue bloquent; seul `Complete` est admis. Le cmdlet ne donne aucun nombre de fichiers ni volume fiable. [DO] |
| `update.component-cleanup` — composants remplacés | Opération DISM sur le magasin de composants Windows, sans parcours direct de `WinSxS`. | Décochée, sensible, confirmation dédiée; absente de la maintenance standard | L’analyse native `AnalyzeComponentStore` peut prendre plusieurs minutes; elle n’est lancée que si cette option est cochée. `StartComponentCleanup` peut supprimer le délai de grâce de 30 jours et réduire les possibilités de retour aux anciennes versions. L’action manuelle se lance uniquement dans Nettoyage. [DISM] |
| `update.component-resetbase` — ResetBase | DISM `/Online /Cleanup-Image /StartComponentCleanup /ResetBase`. | Décochée, confirmation dédiée | Les packages de mise à jour déjà installés ne pourront plus être désinstallés; Microsoft indique que cela ne bloque pas la désinstallation des futurs packages. En conflit avec le nettoyage standard. [DISM] |
| `update.logs` — journaux Windows Update | `%WINDIR%\Logs\WindowsUpdate`. | Indisponible | Les journaux actifs et ceux utiles à une réparation ne sont pas séparés de manière fiable. Aucun fichier supprimé. [WU] |
| `update.history` — historique des mises à jour | `%WINDIR%\SoftwareDistribution\DataStore`. | Indisponible | Le magasin contient l’historique et l’état de Windows Update; aucune suppression directe n’est effectuée. [WU] |
| `update.windows-old` — ancienne installation | `%SYSTEMDRIVE%\Windows.old`. | Indisponible | Peut contenir l’ancien profil et permettre un retour de version; Assistools ne supprime pas ce dossier directement. [DISM] |
| `update.old-drivers` — anciens pilotes | `%WINDIR%\System32\DriverStore\FileRepository`. | Indisponible | Un pilote inutilisé actuellement peut rester requis par un appareil déconnecté ou une restauration; aucune suppression manuelle. [DISM] |
| `cache.thumbnails` — miniatures | `%LOCALAPPDATA%\Microsoft\Windows\Explorer\thumbcache*.db`. | Cochée si présent | Bases reconstruites par l’Explorateur; seules les anciennes cibles valides sont proposées. Explorer n’est jamais arrêté de force. [BLEACH-EXPLORER] |
| `cache.icons` — icônes | `%LOCALAPPDATA%\IconCache.db` et `...\Microsoft\Windows\Explorer\iconcache*.db`. | Décochée | Windows reconstruit ces caches. Les bases verrouillées restent en place. [BLEACH-EXPLORER] |
| `cache.directx-shaders` — shaders DirectX | `%LOCALAPPDATA%\D3DSCache`. | Indisponible tant que l’usage applicatif n’est pas contrôlé | Les jeux ou applications peuvent devoir recompiler les shaders. Assistools ne ferme aucune application graphique. [BLEACH-EXPLORER] |
| `cache.nvidia`, `cache.amd`, `cache.intel` | `%LOCALAPPDATA%\NVIDIA\DXCache`, `AMD\DxCache`, `Intel\ShaderCache`. | Indisponibles | Assistools ne sait pas garantir qu’aucun processus graphique n’utilise ces caches. Aucun processus n’est interrompu. [BLEACH-EXPLORER] |
| `cache.rdp` — cache Bureau à distance | `%LOCALAPPDATA%\Microsoft\Terminal Server Client\Cache`. | Indisponible | Les sessions RDP actives ne sont pas identifiées assez sûrement. Aucun fichier supprimé. [BLEACH-EXPLORER] |
| `cache.store` — Microsoft Store | Commande native `wsreset.exe`; aucun fichier AppX ciblé. | Indisponible | `wsreset.exe` peut ouvrir une fenêtre et ne fournit pas de mesure préalable fiable; Assistools ne réinitialise pas les données des applications. |
| `cache.fonts` — polices | `%WINDIR%\ServiceProfiles\LocalService\AppData\Local\FontCache` et `%WINDIR%\System32\FNTCACHE.DAT`. | Indisponible | Le cache peut être utilisé par le service de polices. Aucun service n’est arrêté. |
| `cache.dns` — DNS | `ipconfig.exe /flushdns`; aucune taille disque n’est associée. | Décochée | Windows résoudra à nouveau les noms; espace récupérable égal à zéro et nombre d’éléments non mesurable. |
| `cache.prefetch` — Prefetch | Fichiers `*.pf` directement dans `%WINDIR%\Prefetch`. | Décochée | Seuls les `.pf` anciens sont proposés. Le démarrage ou le prochain lancement peut être momentanément plus lent. Aucun autre fichier de ce dossier n’est ciblé. [BLEACH-SYSTEM] |
| `logs.dism-archives` — archives DISM | `%WINDIR%\Logs\DISM\dism.log.*` et `dism.log.bak`. | Cochée si présentes | Archives de plus de 30 jours; `dism.log` actif est exclu. [DISM] |
| `logs.cbs-archives` — archives CBS | `%WINDIR%\Logs\CBS\CbsPersist_*.log` et `CbsPersist_*.cab`. | Cochée si présentes | Archives de plus de 30 jours; `CBS.log` actif est exclu. [DISM] |
| `logs.panther` — journaux d’installation | `%WINDIR%\Panther`. | Indisponible | Un journal peut servir à une mise à niveau, réparation ou restauration en cours. Aucun nettoyage de Panther. |
| `logs.event-viewer` — journaux d’événements | `%WINDIR%\System32\winevt\Logs`. | Indisponible | Assistools n’efface pas de journal EVTX entier et ne touche pas aux fichiers actifs. [EVENT] |
| `logs.defender` — historique Defender | Géré par Microsoft Defender. | Indisponible | Protection, détections et quarantaine restent intactes; aucune API de suppression ciblée n’est utilisée. |
| `logs.reliability` — fiabilité Windows | Bases internes de fiabilité. | Indisponible | Les bases internes ne sont pas supprimées arbitrairement. |
| `logs.network` — diagnostics réseau | Emplacements et fichiers variables selon Windows et les composants. | Indisponible | Journaux actifs et archives ne sont pas isolés de façon fiable. |
| `logs.live-kernel` — rapports du noyau | `%WINDIR%\LiveKernelReports`. | Indisponible | Les rapports actifs ou configurés ne sont pas distingués assez sûrement. |
| `recovery.recycle.<lecteur>` — Corbeille | Mesure via `SHQueryRecycleBinW`; vidage du seul volume fixe sélectionné via `SHEmptyRecycleBinW`. | Décochée, confirmation | Réversible par la Corbeille avant vidage, irréversible via cette opération ensuite. Analyse et vidage sont refusés si le jeton du processus diffère du SID de la fenêtre Shell interactive. Aucun parcours manuel de `$Recycle.Bin`. [SHELL] |
| `recovery.restore-point.<id>` — point ancien | Énumération et suppression via l’API System Restore. | Décoché, confirmation | Les trois points les plus récents restent protégés. Les clichés VSS de sauvegarde ne sont pas supprimés. [RESTORE] |
| `recovery.all-restore-points` | Suppression globale des points et clichés. | Indisponible | Risquerait de supprimer les sauvegardes VSS d’autres outils. |
| `recovery.chkdsk` — fragments `.CHK` | `FOUND.000` et fragments de récupération. | Indisponible | Ils peuvent contenir des données personnelles récupérables; jamais assimilés à des temporaires ordinaires. |
| `recovery.recent-documents` | Raccourcis Shell des documents récents et destinations épinglées. | Indisponible | Le tri ne garantit pas la conservation des raccourcis épinglés; aucun effacement. [BLEACH-EXPLORER] |
| `recovery.search-history` | Recherches Explorer / Shell dans le registre utilisateur. | Indisponible | Les mécanismes ne sont pas regroupés sous une suppression ciblée fiable. [BLEACH-EXPLORER] |
| `recovery.run-mru` | `HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\RunMRU`. | Décoché, confirmation | Seules les valeurs `a`–`z` et `MRUList` sont visées; aucun contenu n’est journalisé. [BLEACH-EXPLORER] |
| `recovery.clipboard` | API `EmptyClipboard`; aucune lecture du contenu. | Décoché, confirmation | Le contenu actuel ne pourra plus être collé. L’historique, les éléments épinglés et la synchronisation Windows ne sont pas modifiés. [CLIP] |

## Navigateurs et profils

Les profils sont indépendants et décochés par défaut. Quand l’utilisateur active un profil, les caches de pages, de code (si disponible) et anciens rapports de plantage sont cochés par défaut dans ce profil. Les règles personnelles restent indisponibles ou décochées.

| Navigateur / règle | Racines utilisées | État et effet |
| --- | --- | --- |
| Chrome | `%LOCALAPPDATA%\Google\Chrome\User Data\Default` et `Profile *`; caches locaux sous le dossier de données. | Détection par dossier de profil et fichier `Preferences`. Cache pages : `Cache`, `Media Cache`; code : `Code Cache`. |
| Edge | `%LOCALAPPDATA%\Microsoft\Edge\User Data\Default` et `Profile *`. | Même séparation Chromium; les chemins personnels restent hors analyse si le profil n’est pas activé. |
| Brave | `%LOCALAPPDATA%\BraveSoftware\Brave-Browser\User Data\Default` et `Profile *`. | Même séparation Chromium; pas de lecture du contenu du profil. |
| Vivaldi | `%LOCALAPPDATA%\Vivaldi\User Data\Default` et `Profile *`. | Même séparation Chromium; pas de lecture du contenu du profil. |
| Opera / Opera GX | `%APPDATA%\Opera Software\Opera Stable` / `Opera GX Stable`; caches locaux sous le chemin local correspondant. | Profil Stable détecté par son marqueur `Preferences`; jamais de parcours hors racines validées. |
| Firefox | `profiles.ini` sous `%APPDATA%\Mozilla\Firefox`; profil local correspondant sous `%LOCALAPPDATA%\Mozilla\Firefox`. | Les chemins relatifs sont résolus; chemins externes rejetés. Cache pages : `cache2`; Firefox n’a pas de règle JavaScript indépendante validée. |
| `cache-pages` | Chromium : `<profil>\Cache` et `Media Cache`; Firefox : `<cache-local>\cache2`. | Décoché tant que le profil parent est inactif. Les ressources seront téléchargées à nouveau. |
| `cache-code` | Chromium : `<profil>\Code Cache`. | Cache compilé JavaScript/WebAssembly; le premier chargement peut être plus lent. Indisponible pour Firefox faute de chemin indépendant fiable. |
| `crash-reports` | Chromium : `<données utilisateur>\Crashpad\reports` et `Crash Reports`; Firefox : `<profil>\minidumps`. | Rapports de plus de 30 jours seulement. Les chemins Chromium sont sous la racine des données utilisateur, pas dans `Default`/`Profile *`. |
| `cache-graphics` | Chromium : `GPUCache`, `ShaderCache`, `GrShaderCache`, `GraphiteDawnCache`, `DawnGraphiteCache`, `DawnWebGPUCache`; Firefox : `shader-cache`. | Indisponible tant que l’utilisation graphique n’est pas contrôlée. |
| `cookies`, `history`, `downloads`, `site-data`, `sessions` | Fichiers SQLite et dossiers profil tels que `Network\Cookies`, `History`, `places.sqlite`, `Local Storage`, `IndexedDB`, `Service Worker`, `Sessions`. | Indisponibles. Aucun mot de passe, cookie, favori, session, onglet ou historique n’est supprimé. Aucun fichier téléchargé n’est supprimé avec l’entrée d’historique. |

Avant toute suppression, le nom de processus du navigateur est revérifié pour chaque candidat. Si le navigateur est actif, l’opération est bloquée; Assistools ne ferme ni fenêtre ni processus.

## Références

- [TEMP] Microsoft : [GetTempPathW](https://learn.microsoft.com/en-us/windows/win32/api/fileapi/nf-fileapi-gettemppathw), [GetTempPath2W](https://learn.microsoft.com/en-us/windows/win32/api/fileapi/nf-fileapi-gettemppath2w), [SHGetKnownFolderPath](https://learn.microsoft.com/en-us/windows/win32/api/shlobj_core/nf-shlobj_core-shgetknownfolderpath).
- [WER] Microsoft : [WER reports](https://learn.microsoft.com/en-us/windows-server/failover-clustering/troubleshooting-using-wer-reports), [WER settings](https://learn.microsoft.com/en-us/windows/win32/wer/wer-settings).
- [WU] Microsoft : [Windows Update logs](https://learn.microsoft.com/en-us/windows/deployment/update/windows-update-logs), [Get-BitsTransfer](https://learn.microsoft.com/en-us/powershell/module/bitstransfer/get-bitstransfer).
- [DO] Microsoft : [Get-DeliveryOptimizationStatus](https://learn.microsoft.com/en-us/powershell/module/deliveryoptimization/get-deliveryoptimizationstatus), [job states and pinned files](https://learn.microsoft.com/en-us/windows/deployment/do/waas-delivery-optimization-monitor), [Delete-DeliveryOptimizationCache](https://learn.microsoft.com/en-us/powershell/module/deliveryoptimization/delete-deliveryoptimizationcache), [default cache location and workflow](https://learn.microsoft.com/en-us/windows/deployment/do/delivery-optimization-workflow).
- [DISM] Microsoft : [package servicing options](https://learn.microsoft.com/en-us/windows-hardware/manufacture/desktop/dism-operating-system-package-servicing-command-line-options), [clean up WinSxS](https://learn.microsoft.com/en-us/windows-hardware/manufacture/desktop/clean-up-the-winsxs-folder).
- [BLEACH-EXPLORER] BleachBit: [Windows Explorer cleaners](https://github.com/bleachbit/bleachbit/blob/master/cleaners/windows_explorer.xml); [BLEACH-SYSTEM] [Windows system cleaners](https://github.com/bleachbit/bleachbit/blob/master/bleachbit/Cleaner.py).
- [SHELL] Microsoft: [SHQueryRecycleBinW](https://learn.microsoft.com/en-us/windows/win32/api/shellapi/nf-shellapi-shqueryrecyclebinw), [SHEmptyRecycleBinW](https://learn.microsoft.com/en-us/windows/win32/api/shellapi/nf-shellapi-shemptyrecyclebinw).
- [MFT] Microsoft: [FSCTL_ENUM_USN_DATA](https://learn.microsoft.com/en-us/windows/win32/api/winioctl/ni-winioctl-fsctl_enum_usn_data) pour l'énumération des enregistrements MFT NTFS.
- [RESTORE] Microsoft: [System Restore functions](https://learn.microsoft.com/en-us/windows/win32/sr/system-restore-functions).
- [EVENT] Microsoft: [Windows Event Log functions](https://learn.microsoft.com/en-us/windows/win32/wes/windows-event-log-functions).
- [CLIP] Microsoft: [EmptyClipboard](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-emptyclipboard).
- Chromium: [user data directory and profile layout](https://chromium.googlesource.com/chromium/src/+/HEAD/docs/user_data_dir.md); Mozilla: [Firefox profiles](https://firefox-source-docs.mozilla.org/toolkit/profile/index.html).
