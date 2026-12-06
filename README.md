
# Assistools – Maintenance et réparation Windows

**Assistools** est un logiciel gratuit, portable et open source conçu pour diagnostiquer et réparer Windows, nettoyer votre ordinateur, analyser l'espace de stockage, sauvegarder vos données personnelles et maintenir vos logiciels à jour depuis une seule interface.

Développé par [Assistouest Informatique](https://assistouest.fr/), cet utilitaire s'adresse aussi bien aux particuliers souhaitant entretenir leur PC qu'aux professionnels et techniciens informatiques.

![Interface d'Assistools V4](https://assistouest.fr/wp-content/uploads/2026/12/Capture-decran-2026-12-06-193011.png)

---

## Fonctionnalités principales

* **Maintenance et réparation de Windows** : Diagnostic du magasin de composants avec DISM ScanHealth, réparation avec DISM RestoreHealth et vérification de l'intégrité des fichiers système avec SFC.
* **Nettoyage de Windows** : Analyse de l'espace récupérable et suppression des fichiers temporaires, du contenu de la corbeille et des anciens fichiers de Windows Update.
* **Nettoyage des navigateurs** : Suppression sélective des caches, cookies, historiques et données de navigation de Chrome, Edge, Firefox, Brave, Opera et Opera GX.
* **Analyse du stockage** : Visualisation interactive de l'espace disque pour identifier les fichiers et dossiers volumineux et accéder directement à leur emplacement dans l'Explorateur Windows.
* **Sauvegarde des données personnelles** : Détection automatique des dossiers personnels, rapatriement des fichiers OneDrive disponibles uniquement en ligne et création d'archives ZIP64 autonomes avec compression réglable et contrôle CRC facultatif.
* **Optimisation des disques** : Défragmentation des disques durs (HDD) et optimisation TRIM des SSD à l'aide des outils natifs de Windows.
* **Mise à jour des logiciels** : Recherche et installation groupée des mises à jour des applications compatibles avec le gestionnaire de paquets WinGet.
* **Debloat** : Désinstallation sélective des applications Appx/UWP prises en charge, protection des paquets système non supprimables et réenregistrement des manifestes des applications encore présentes.
* **Analyse antivirus** : Exécution d'une analyse rapide avec Microsoft Defender lorsqu'il est actif.
* **Point de restauration** : Tentative de création ou de réutilisation d'un point de restauration système avant la maintenance.
* **Journal d'exécution** : Suivi des opérations en temps réel, consultation des résultats, identification des erreurs et export du journal.

## Téléchargement et utilisation

Assistools V4 est un logiciel portable qui ne nécessite aucune installation, aucun compte ni aucun abonnement.

👉 **[Télécharger Assistools depuis le site officiel](https://assistouest.fr/logiciel-maintenance-informatique/)**

1. Rendez-vous sur la page officielle via le lien ci-dessus.
2. Téléchargez la dernière version d'Assistools.
3. Exécutez le fichier téléchargé et acceptez l'élévation des privilèges administrateur.
4. Sélectionnez les opérations de maintenance souhaitées ou utilisez les fonctionnalités disponibles dans la barre latérale.

Les empreintes SHA-256 des fichiers distribués sont disponibles sur le site officiel afin de vérifier leur intégrité.

> **Note de sécurité :** Assistools nécessite des privilèges administrateur pour intervenir sur les composants protégés de Windows. Ces opérations peuvent déclencher des avertissements de sécurité de certains antivirus, de Windows SmartScreen ou de Smart App Control. Un avertissement ne constitue pas à lui seul la preuve d'un faux positif. En cas de doute sur la fiabilité d'un fichier, ne l'exécutez pas et ne désactivez pas vos protections.

## Développement

Assistools V4 a été entièrement réécrit en **Rust** avec une interface graphique reposant sur **egui et eframe**. Le logiciel exploite les API et les outils natifs de Windows.

La compilation statique du runtime C de Microsoft permet de distribuer un exécutable portable sans installation séparée du runtime Visual C++ correspondant.

### Technologies utilisées

* Rust (édition 2024)
* egui / eframe
* Windows API
* WinGet
* ZIP64
* Serde
* Lucide Icons

### Compilation et vérification du code

```bash
cargo fmt -- --check
cargo test
cargo clippy --all-targets --all-features
cargo build --release --target x86_64-pc-windows-msvc
```

## Versions du projet

| Version | Technologie | Distribution | Branche |
| --- | --- | --- | --- |
| Assistools V4 | Rust / egui | Portable | [Portable](https://github.com/Assistouest/assistools/tree/Portable) |
| Assistools V3 | C# / WinUI 3 | Avec installation | [main](https://github.com/Assistouest/assistools/tree/main) |

## Licence

Assistools V4 est un logiciel gratuit et open source distribué sous licence [MIT](LICENSE).

Son code source peut être consulté, modifié et redistribué conformément aux conditions de cette licence.

Créé et maintenu par **Adrien Piron** de [Assistouest Informatique](https://assistouest.fr/), entreprise de dépannage et de maintenance informatique située à Nantes.

* [Présentation officielle et téléchargement d'Assistools](https://assistouest.fr/logiciel-maintenance-informatique/)
* [Assistouest Live CD](https://assistouest.fr/assistouest-live-cd/)
* [Tutoriels et actualités informatiques](https://assistouest.fr/blog/)
