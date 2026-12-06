# Assistools

Assistools est un outil portable de maintenance et de réparation, avec une interface simple et un journal temps réel.

## Versionnage

La version actuelle est **4.0.107**. À chaque évolution livrée, incrémenter uniquement le dernier chiffre de 0.0.1, même pour une fonctionnalité majeure.

## Sauvegarde

La page Sauvegarde détecte les dossiers connus du profil Windows de la session interactive et les racines OneDrive ou Nextcloud disponibles. Des dossiers peuvent être ajoutés manuellement. L’analyse reste facultative ; la création recense les fichiers elle-même et refuse de conserver une archive incomplète.

Le dossier par défaut est `C:\Backup`. Assistools le crée si nécessaire et enregistre durablement tout changement d’emplacement dans les préférences utilisateur. La boîte « Enregistrer sous » s’ouvre dans ce dossier, tout en permettant de choisir une autre destination. La bibliothèque « Mes sauvegardes » actualise les archives ZIP valides, leur date de création, leur taille et les actions pour les ouvrir, afficher leur emplacement ou les supprimer après confirmation.

Les archives sont complètes, autonomes et compatibles ZIP64. Le moteur exclut le dossier de sauvegarde configuré, les archives Assistools reconnues et ses dossiers temporaires. Le mode de compression se choisit avec un seul menu : Deflate 1 par défaut, Deflate 6, Deflate 9 ou Stored. Le contrôle CRC ZIP après création est facultatif et désactivé par défaut ; aucune extraction n’est effectuée.

La progression de création s’affiche dans une fenêtre modale qui bloque la navigation et permet d’annuler. Une archive interrompue avant sa finalisation est supprimée. Les fichiers cloud reconnus comme incomplets sont téléchargés avant la copie ; les fichiers inaccessibles ou modifiés empêchent de déclarer la sauvegarde complète.

Le téléchargement automatique utilise l’API Windows Cloud Files. Les anciens fichiers virtuels à suffixe tels que `.nextcloud` ne fournissent pas cette interface : ils sont signalés et empêchent une conclusion de sauvegarde complète. Ils doivent être rendus disponibles localement dans leur client avant une nouvelle sauvegarde.
## Pipeline « Lancer maintenant »

1. Vérification du token administrateur et préparation des outils système.
2. Diagnostic DISM facultatif, réparation DISM et SFC selon les cases cochées.
3. Purge des gestionnaires Cleanmgr autorisés et sélectionnés, dont le nettoyage Windows Update. Cette étape utilise l'API native de Windows et ne lance pas une analyse détaillée préalable.
4. Analyse rapide Microsoft Defender si son antivirus est actif, puis optimisation des lecteurs. La sortie de l’outil Microsoft est affichée dans le journal ; sa progression n’est pas estimée lorsqu’aucune mesure n’est fournie.
5. Rapport final avec résultats SFC, codes DISM, journaux système, durée et erreurs.

La page Nettoyage permet d'analyser les gestionnaires Cleanmgr et les caches de navigateurs avant leur suppression. Les options qui touchent aux fichiers personnels, aux anciens pilotes, à Windows.old ou aux outils de récupération restent manuelles et demandent confirmation.

Le nettoyage des navigateurs ferme de force les navigateurs concernés, y compris leurs tâches en arrière-plan. Enregistrez le travail ouvert avant de le lancer. Les éléments sélectionnés sont de nouveau recensés après la fermeture, puis les fichiers sont vérifiés immédiatement avant leur suppression. Si un navigateur se relance ou qu'un fichier change de nouveau pendant le nettoyage, les fichiers concernés sont conservés et le résultat explique les opérations incomplètes.

## Debloat

La page Debloat utilise uniquement les paquets Appx/UWP installés sur le PC et masque les applications absentes. Le catalogue comprend notamment WhatsApp, Adobe Express et LinkedIn. Les suppressions ciblent des noms de paquet exacts et respectent les indicateurs `NonRemovable` et `IsFramework`. Photos, Caméra, Adobe Express et les utilitaires OEM ne sont pas présélectionnés.

Le bouton de réparation réenregistre les manifestes Appx encore présents dans Windows. Il ne retélécharge pas les applications complètement supprimées ; celles-ci peuvent être réinstallées depuis le Microsoft Store ou Windows Update.

DISM et SFC restent séquentiels. Le journal masque les barres natives répétitives, affiche la progression en pourcentage et colore distinctement les erreurs. Les journaux détaillés sont %windir%\Logs\DISM\dism.log et %windir%\Logs\CBS\CBS.log.


## Développement

    cargo fmt -- --check
    cargo test
    cargo clippy --all-targets --all-features
    cargo build --target x86_64-pc-windows-msvc

Le manifeste app.manifest demande l'élévation administrateur au lancement. Pour exécuter les tests sans invite UAC, le build script accepte explicitement ASSISTOOLS_SKIP_MANIFEST=1 ; ce mode ne doit jamais être utilisé pour le binaire distribué.

En phase de développement, construire uniquement le profil Debug. Le profil de distribution Release active le CRT statique MSVC afin que le binaire portable ne dépende pas de VCRUNTIME140.dll installé à côté ou dans le PATH.

Les journaux sont écrits dans %TEMP%\Assistools.

## Sécurité

Le moteur ne passe jamais par cmd.exe ou PowerShell pour DISM/SFC : il lance uniquement les exécutables absolus System32\dism.exe et System32\sfc.exe, avec stdout/stderr capturés. Le nettoyage Windows appelle les gestionnaires Cleanmgr enregistrés et autorisés. Les chemins des navigateurs sont validés, les racines ne sont jamais supprimées et les points de reparse sont ignorés.
