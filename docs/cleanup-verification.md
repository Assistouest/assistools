# Nettoyage : règles et vérification

## Parcours

- La découverte au démarrage repère les règles et profils navigateur. Elle ne parcourt pas le contenu des fichiers et ne lance pas DISM.
- À l'ouverture, la page Nettoyage n'effectue qu'une détection légère. Son bouton principal analyse uniquement les règles cochées; après une analyse réussie, ce même bouton lance le nettoyage. Toute modification de sélection invalide les parcours de fichiers et impose une nouvelle analyse. Les mesures rapides de la Corbeille restent visibles et sont actualisées si elle est sélectionnée. Le tableau de bord Maintenance présente les options Cleanmgr automatiques comme des étapes indépendantes décochables.
- La sélection de la page Nettoyage est enregistrée dans les préférences Assistools. Les options Cleanmgr partagées sont synchronisées individuellement avec Maintenance; le tableau de bord ne reconstruit pas un second inventaire.
- Une analyse de fichiers est plafonnée à 20 000 candidats par règle. Pour les navigateurs, une estimation tronquée est signalée et le nettoyage traite les fichiers sélectionnés par lots successifs. Pour les autres règles, une liste tronquée bloque l'exécution concernée.
- Après la fermeture des navigateurs, les règles sélectionnées sont recensées à nouveau : l'analyse initiale fournit une estimation, elle ne fige pas la liste des fichiers à supprimer. Le nettoyage revalide l'identité, la taille et la date de modification de chaque candidat immédiatement avant sa suppression. Les liens, chemins redirigés, fichiers qui changent après ce nouveau recensement et fichiers verrouillés sont conservés.

## Validation Cleanmgr 4.0.80

- L'aperçu est indicatif : à l'exécution, chaque gestionnaire sélectionné est initialisé puis analysé et purgé sur la même instance COM. La purge demande tous les éléments éligibles (`-1`), même si l'aperçu était nul. Une erreur de mesure ne décoche plus l'opération.
- Un test Windows isolé utilise le `DataDrivenCleaner` natif, une clé de registre volatile propre au test et des fichiers temporaires. Il vérifie la suppression des fichiers modifiés ou créés après l'aperçu, y compris si cet aperçu était nul, et la conservation d'un fichier extérieur à la sélection. Il reproduit aussi les paramètres de `DownloadsFolder` sur une arborescence temporaire exclusivement.
- Les gestionnaires Windows présents ont été interrogés en lecture seule. La catégorie `DownloadsFolder` mesurait environ 3 Go lors de cette vérification ; ces fichiers personnels n'ont pas été supprimés. Elle reste décochée par défaut et la sélection sensible groupée détaille les actions incluses.
- L'Historique des fichiers est vérifié avec `IFhConfigMgr::LoadConfiguration` et `GetDefaultTarget`, sans créer ni modifier la configuration. Sans destination, le nettoyage est passé avec une indication ; sinon `FhManagew.exe -cleanup 0 -quiet` reste l'outil d'exécution. La quantité réellement libérée n'est pas systématiquement communiquée par Windows.
- Références Microsoft : [cycle des gestionnaires](https://learn.microsoft.com/en-us/windows/win32/lwef/disk-cleanup), [Purge et demande de suppression complète](https://learn.microsoft.com/en-us/windows/win32/api/emptyvc/nf-emptyvc-iemptyvolumecache-purge), [progression de purge](https://learn.microsoft.com/en-us/windows/win32/api/emptyvc/nf-emptyvc-iemptyvolumecachecallback-purgeprogress), [destination de l'Historique](https://learn.microsoft.com/en-us/windows/win32/api/fhcfg/nf-fhcfg-ifhconfigmgr-getdefaulttarget), [FhManagew](https://learn.microsoft.com/en-us/windows/win32/devnotes/fhmanagew-exe).
## Règles principales

| Règle | Mesure et garde-fous |
| --- | --- |
| Temporaire du compte | Chemins Temp résolus pour le compte courant; fichiers âgés d'au moins 48 heures. |
| Temporaire Windows | Enfants directs du dossier Temp Windows; même délai de 48 heures. |
| Rapports WER archivés | `ReportArchive` seulement, après 30 jours; `ReportQueue` n'est pas parcouru. |
| Cache de téléchargement Windows Update | Fichiers âgés d'au moins 48 heures; l'état de BITS, Windows Update et du système doit être sûr avant l'arrêt temporaire des services. |
| Magasin de composants | Analyse et entretien via DISM. L'analyse indique le nombre de packages récupérables et la recommandation de nettoyage, mais DISM ne fournit pas une estimation fiable en octets. Aucun fichier de `WinSxS` n'est supprimé directement. |
| Corbeille | Mesure et vidage par lecteur fixe via l'API Shell; aucun parcours manuel de `$Recycle.Bin`. |
| Points de restauration | Énumération et suppression via les fonctions System Restore; l'action demande confirmation. |
| Navigateurs | Détection de profils standards, options par profil repliées et sélection indépendante. Un profil désactivé n'est pas parcouru par l'analyse; son activation après une analyse impose une nouvelle mesure. Le nettoyage ferme de force les processus des navigateurs sélectionnés, puis vérifie à nouveau leur absence avant chaque suppression. Si la fermeture échoue ou si le navigateur se relance, les fichiers concernés sont conservés et le motif est affiché. Les règles de cache excluent les bases d'historique, cookies, mots de passe, favoris et sessions. |

ResetBase, presse-papiers, historique personnel et autres actions sensibles sont désactivés par défaut ou requièrent une confirmation. Les actions pour lesquelles le chemin, l'état d'utilisation ou une mesure pré-suppression n'est pas assez fiable restent indisponibles.

## Tests de profils

Les tests créent des profils synthétiques dans des dossiers temporaires uniques : plusieurs profils Chromium, profils Firefox relatifs, et chemins Firefox sortant du dossier de profils. Ils vérifient la détection et les exclusions sans ouvrir, lire ou nettoyer les profils réels de l'utilisateur.

## Validation de la version 4.0.28

- `cargo fmt --all -- --check`, `cargo check --target x86_64-pc-windows-msvc --offline --locked`, `cargo test --target x86_64-pc-windows-msvc --offline --locked` et `cargo clippy --all-targets --target x86_64-pc-windows-msvc --offline --locked` terminent avec succès. Les 64 tests passent; Clippy signale des avertissements existants, sans erreur.
- Le binaire racine est construit depuis le profil `Debug` (`cargo build --target x86_64-pc-windows-msvc --offline --locked`); aucune sortie `Release` n'est utilisée.
- Les profils de test réels ont été créés uniquement sous `%TEMP%\AssistoolsProfileValidation`, avec des dossiers utilisateur distincts pour Chrome, Edge, Brave, Opera et Vivaldi. Ces instances étaient isolées par `--user-data-dir`, sans synchronisation ni navigation; elles ne partagent pas les profils personnels standards. Le profil Edge déjà ouvert dans la session n'a pas été arrêté ni inspecté.
- Firefox n'était pas disponible pour un lancement isolé. Sa découverte a été vérifiée avec un profil synthétique, son `profiles.ini`, un cache `cache2`, des bases factices d'historique et de cookies et un ancien rapport de plantage. Les tests vérifient que seuls les caches sont candidats et que ces fichiers personnels restent intacts.
- Les tests unitaires couvrent la détection de profils nommés, les profils Opera, les chemins Firefox relatifs et hors racines, le blocage quand un navigateur tourne, et la conservation des historiques, mots de passe, favoris et sessions.
- L'état Delivery Optimization n'a pas permis de lancer un nettoyage réel pendant cette validation : l'interrogation non élevée est refusée par Windows, et la dernière observation élevée disponible indiquait des tâches `Caching`. Par conception, `Caching` bloque cette opération. Aucun nettoyage du cache Delivery Optimization n'a été exécuté.
- La section Nettoyage du tableau de bord liste séparément les options Cleanmgr automatiques; les règles détaillées, échantillons de chemins et sélections par profil se trouvent uniquement dans la page Nettoyage.

## Analyse DISM++ : recherche

Les documents publics de Dism++ présentent son outil comme fondé sur l'interface CBS de bas niveau. Son catalogue de nettoyage associe les composants WinSxS remplacés à une routine interne `DismComponentCleanup`; sa documentation indique que le scan affiche l'espace récupérable. Le dépôt public contient les règles et les descriptions, mais pas l'implémentation de cette routine interne. Il ne permet donc pas de reproduire ou d'auditer précisément son algorithme rapide.

Assistools ne reprend pas une interface CBS non documentée, dont le comportement peut varier selon la version de Windows. La page Nettoyage utilise l'analyse Microsoft `DISM /Online /Cleanup-Image /AnalyzeComponentStore` uniquement si l'utilisateur coche explicitement l'action composants; cette commande est officielle mais peut être longue. Le nettoyage manuel réutilise le résultat de cette analyse au lieu d'en lancer une seconde. La maintenance standard ne lance jamais `StartComponentCleanup`.

## Ordre et méthodes de préanalyse

La Corbeille est mesurée par `SHQueryRecycleBinW`, qui retourne rapidement taille et nombre d'éléments sans parcourir ses fichiers. Les répertoires ne sont énumérés que pour les règles cochées. Les navigateurs et l'analyse DISM restent en fin de parcours; DISM se lance après les autres règles seulement si l'action sensible a été cochée. Les séquences de points de restauration choisies sont revérifiées dans une seule interrogation partagée.

Le scanner MFT de Stockage récupère les enregistrements d'un volume entier. L'IOCTL Windows `FSCTL_ENUM_USN_DATA` ne prend pas de filtre de répertoire; l'utiliser pour une règle locale obligerait à lire des données hors de son périmètre. La page Nettoyage garde donc ses parcours bornés aux chemins de chaque règle.

## Validation de la version 4.0.29

- `cargo fmt --all -- --check`, `cargo check`, les tests et Clippy Windows x64 passent; les 65 tests réussissent. Clippy signale encore des avertissements existants; aucun build Release n'a été lancé.
- `Assistools.exe` à la racine provient de `target\x86_64-pc-windows-msvc\debug\assistools.exe`; FileVersion et ProductVersion `4.0.29.0`, taille 35 680 256 octets, SHA-256 `AF63C4DDA15AB7BDF0B6099663262490CDBDC079CFF5CED02F90CACDCE502475`. Le binaire racine et le build Debug ont la même empreinte.
- La mesure Shell de la Corbeille est actualisée uniquement pour les lecteurs sélectionnés. Les composants avancés apparaissent après les autres sections et leur analyse DISM s'exécute en dernier, si explicitement sélectionnée.

Microsoft distingue les effets : `/StartComponentCleanup` supprime immédiatement les versions remplacées, sans le délai de grâce de 30 jours de la tâche automatique; `/ResetBase` empêche de désinstaller les packages déjà installés, mais ne bloque pas la désinstallation de futurs packages. Assistools garde ces actions hors de la maintenance de routine et demande une confirmation pour le nettoyage manuel.

## Références techniques

- [GetTempPathW](https://learn.microsoft.com/en-us/windows/win32/api/fileapi/nf-fileapi-gettemppathw), [GetTempPath2W](https://learn.microsoft.com/en-us/windows/win32/api/fileapi/nf-fileapi-gettemppath2w) et [SHGetKnownFolderPath](https://learn.microsoft.com/en-us/windows/win32/api/shlobj_core/nf-shlobj_core-shgetknownfolderpath) pour les chemins Windows.
- [DISM : options de maintenance des packages](https://learn.microsoft.com/en-us/windows-hardware/manufacture/desktop/dism-operating-system-package-servicing-command-line-options) et [détermination de la taille réelle de WinSxS](https://learn.microsoft.com/en-us/windows-hardware/manufacture/desktop/determine-the-actual-size-of-the-winsxs-folder).
- Dism++ : [description de son interface CBS de bas niveau](https://github.com/Chuyu-Team/Dism-Multi-language/blob/master/www.chuyu.me/en.xml#L277), [règles publiques de nettoyage WinSxS](https://github.com/Chuyu-Team/Dism-Multi-language/blob/master/Data.xml#L2161-L2241) et [parcours de scan de l'espace récupérable](https://github.com/Chuyu-Team/Dism-Multi-language/blob/master/www.chuyu.me/en/library/Dism2Dism%2B%2B.md#L486-L488).
- Microsoft : [différences entre la tâche automatique, `StartComponentCleanup` et `ResetBase`](https://learn.microsoft.com/en-us/windows-hardware/manufacture/desktop/clean-up-the-winsxs-folder?view=windows-11).
- [SHQueryRecycleBinW](https://learn.microsoft.com/en-us/windows/win32/api/shellapi/nf-shellapi-shqueryrecyclebinw) et [SHEmptyRecycleBinW](https://learn.microsoft.com/en-us/windows/win32/api/shellapi/nf-shellapi-shemptyrecyclebinw).
- [FSCTL_ENUM_USN_DATA](https://learn.microsoft.com/en-us/windows/win32/api/winioctl/ni-winioctl-fsctl_enum_usn_data), qui énumère des enregistrements MFT du volume NTFS.
- [Fonctions System Restore](https://learn.microsoft.com/en-us/windows/win32/sr/system-restore-functions).
- [Répertoire de données utilisateur Chromium](https://chromium.googlesource.com/chromium/src/+/HEAD/docs/user_data_dir.md) et [profils Firefox](https://firefox-source-docs.mozilla.org/toolkit/profile/index.html).
