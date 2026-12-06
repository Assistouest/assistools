use std::{
    io::{BufRead, BufReader, Read},
    process::{Command, Stdio},
    sync::mpsc::{self, Receiver, Sender},
    thread,
};

use crate::windows::encoding::decode_windows_output;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DebloatAction {
    Scan,
    Remove,
    Repair,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DebloatConfirmation {
    Remove,
    Repair,
}

#[derive(Clone, Copy, Debug)]
pub struct DebloatApp {
    pub id: &'static str,
    pub name: &'static str,
    pub category: &'static str,
    pub description: &'static str,
    pub package_names: &'static [&'static str],
    pub selected_by_default: bool,
}

// Catalogue recoupé avec Win11Debloat 2026.10.30 et des inventaires publics Appx.
// Les correspondances restent exactes (aucun wildcard) et seules les applis présentes sont affichées.
pub const APP_CATALOG: &[DebloatApp] = &[
    app(
        "bing-news",
        "Actualités Microsoft",
        "Microsoft",
        "Flux d’actualités fourni avec certaines éditions de Windows.",
        &["Microsoft.BingNews", "Microsoft.News"],
        true,
    ),
    app(
        "bing-weather",
        "Météo Microsoft",
        "Microsoft",
        "Application météo Microsoft ; le widget de la barre des tâches peut aussi l’utiliser.",
        &["Microsoft.BingWeather"],
        true,
    ),
    app(
        "copilot",
        "Copilot",
        "Microsoft",
        "Application Copilot. Son retrait ne désactive pas les fonctions Copilot intégrées ailleurs dans Windows.",
        &["Microsoft.Copilot"],
        true,
    ),
    app(
        "bing-search",
        "Microsoft Start / recherche Bing",
        "Microsoft",
        "Composant d’actualités et de recherche web. Vérifiez ses effets sur les résultats web de la recherche Windows.",
        &["Microsoft.BingSearch"],
        false,
    ),
    app(
        "get-help",
        "Obtenir de l’aide",
        "Microsoft",
        "Application d’assistance Microsoft ; certains liens d’aide de Windows l’ouvrent.",
        &["Microsoft.GetHelp"],
        false,
    ),
    app(
        "get-started",
        "Conseils / prise en main",
        "Microsoft",
        "Guides de prise en main et conseils Windows.",
        &["Microsoft.Getstarted"],
        true,
    ),
    app(
        "solitaire",
        "Microsoft Solitaire Collection",
        "Jeux",
        "Collection de jeux de cartes Microsoft.",
        &["Microsoft.MicrosoftSolitaireCollection"],
        true,
    ),
    app(
        "cortana",
        "Cortana",
        "Microsoft",
        "Ancienne application Cortana, encore présente sur certaines installations.",
        &["Microsoft.549981C3F5F10"],
        true,
    ),
    app(
        "3d-viewer",
        "Visionneuse 3D",
        "Création",
        "Visionneuse de modèles 3D, surtout présente sur des installations plus anciennes.",
        &["Microsoft.Microsoft3DViewer"],
        true,
    ),
    app(
        "mixed-reality",
        "Portail de réalité mixte",
        "Création",
        "À conserver si vous utilisez un casque Windows Mixed Reality.",
        &["Microsoft.MixedReality.Portal"],
        true,
    ),
    app(
        "print-3d",
        "Impression 3D",
        "Création",
        "Application d’impression 3D.",
        &["Microsoft.Print3D"],
        true,
    ),
    app(
        "messaging",
        "Messagerie Windows",
        "Microsoft",
        "Ancienne application de messagerie, généralement absente des Windows récents.",
        &["Microsoft.Messaging"],
        true,
    ),
    app(
        "wallet",
        "Microsoft Wallet",
        "Microsoft",
        "Ancienne application portefeuille, généralement absente des Windows récents.",
        &["Microsoft.Wallet"],
        true,
    ),
    app(
        "network-speed-test",
        "Network Speed Test",
        "Microsoft",
        "Ancienne application de test de débit réseau.",
        &["Microsoft.NetworkSpeedTest"],
        true,
    ),
    app(
        "office-hub",
        "Microsoft 365 / Office",
        "Productivité",
        "Hub de raccourcis et de promotion Microsoft 365 ; les applications Office classiques ne sont pas concernées.",
        &["Microsoft.MicrosoftOfficeHub"],
        true,
    ),
    app(
        "onenote",
        "OneNote (Store)",
        "Productivité",
        "Version Store de OneNote ; une version installée avec Office est indépendante.",
        &["Microsoft.Office.OneNote"],
        false,
    ),
    app(
        "sway",
        "Microsoft Sway",
        "Productivité",
        "Application Sway, rarement installée sur les PC récents.",
        &["Microsoft.Office.Sway"],
        true,
    ),
    app(
        "mail-calendar",
        "Courrier et calendrier",
        "Productivité",
        "Ancienne application Courrier et calendrier ; le nouvel Outlook est séparé.",
        &["microsoft.windowscommunicationsapps"],
        true,
    ),
    app(
        "outlook",
        "Outlook (nouveau)",
        "Productivité",
        "Nouvelle application Outlook pour Windows.",
        &["Microsoft.OutlookForWindows"],
        false,
    ),
    app(
        "teams",
        "Microsoft Teams",
        "Productivité",
        "Application Teams personnelle ; vérifiez que vous n’en avez pas besoin avant de la retirer.",
        &["MSTeams", "MicrosoftTeams"],
        false,
    ),
    app(
        "skype",
        "Skype",
        "Communication",
        "Application Skype, encore présente sur certaines installations.",
        &["Microsoft.SkypeApp"],
        true,
    ),
    app(
        "clipchamp",
        "Clipchamp",
        "Création",
        "Éditeur vidéo Clipchamp.",
        &["Clipchamp.Clipchamp"],
        true,
    ),
    app(
        "power-automate",
        "Power Automate",
        "Productivité",
        "Outil d’automatisation de flux de travail.",
        &["Microsoft.PowerAutomateDesktop"],
        true,
    ),
    app(
        "todo",
        "Microsoft To Do",
        "Productivité",
        "Gestionnaire de tâches Microsoft To Do.",
        &["Microsoft.Todos"],
        true,
    ),
    app(
        "people",
        "Contacts / Personnes",
        "Microsoft",
        "Application Contacts, liée à l’ancien Courrier sur certaines versions.",
        &["Microsoft.People"],
        true,
    ),
    app(
        "maps",
        "Cartes Windows",
        "Microsoft",
        "Cartes hors ligne et navigation Windows.",
        &["Microsoft.WindowsMaps"],
        true,
    ),
    app(
        "feedback-hub",
        "Hub de commentaires",
        "Microsoft",
        "Outil de retour d’expérience et de signalement à Microsoft.",
        &["Microsoft.WindowsFeedbackHub"],
        true,
    ),
    app(
        "dev-home",
        "Dev Home",
        "Développement",
        "Tableau de bord pour développeurs.",
        &["Microsoft.Windows.DevHome"],
        true,
    ),
    app(
        "phone-link",
        "Mobile connecté",
        "Communication",
        "Connexion du téléphone à Windows : notifications, photos et fonctions de continuité.",
        &["Microsoft.YourPhone", "MicrosoftWindows.CrossDevice"],
        false,
    ),
    app(
        "quick-assist",
        "Assistance rapide",
        "Système",
        "Outil d’assistance à distance Windows.",
        &["MicrosoftCorporationII.QuickAssist"],
        false,
    ),
    app(
        "family-safety",
        "Microsoft Family",
        "Famille",
        "Fonctions de contrôle parental et de sécurité familiale.",
        &["MicrosoftCorporationII.MicrosoftFamily"],
        false,
    ),
    app(
        "power-bi",
        "Power BI",
        "Productivité",
        "Application Power BI, surtout utilisée en entreprise.",
        &["Microsoft.MicrosoftPowerBIForWindows"],
        false,
    ),
    app(
        "whiteboard",
        "Microsoft Whiteboard",
        "Productivité",
        "Tableau blanc numérique, notamment utilisé sur les appareils tactiles.",
        &["Microsoft.Whiteboard"],
        false,
    ),
    app(
        "alarms",
        "Horloge et alarmes",
        "Utilitaires",
        "Alarmes, minuteur et sessions de concentration.",
        &["Microsoft.WindowsAlarms"],
        false,
    ),
    app(
        "sound-recorder",
        "Enregistreur vocal",
        "Multimédia",
        "Enregistreur audio Windows.",
        &["Microsoft.WindowsSoundRecorder"],
        false,
    ),
    app(
        "photos",
        "Photos",
        "Multimédia",
        "Visionneuse et gestionnaire de photos. Non sélectionnée par défaut.",
        &["Microsoft.Windows.Photos"],
        false,
    ),
    app(
        "camera",
        "Caméra",
        "Multimédia",
        "Application Caméra Windows. Non sélectionnée par défaut.",
        &["Microsoft.WindowsCamera"],
        false,
    ),
    app(
        "calculator",
        "Calculatrice",
        "Utilitaires",
        "Calculatrice Windows.",
        &["Microsoft.WindowsCalculator"],
        false,
    ),
    app(
        "notepad",
        "Bloc-notes",
        "Utilitaires",
        "Bloc-notes Windows.",
        &["Microsoft.WindowsNotepad"],
        false,
    ),
    app("paint", "Paint", "Création", "Application Paint moderne.", &["Microsoft.Paint"], false),
    app(
        "paint-3d",
        "Paint 3D",
        "Création",
        "Ancienne application Paint 3D, distincte de Paint.",
        &["Microsoft.MSPaint"],
        false,
    ),
    app(
        "snipping-tool",
        "Outil Capture d’écran",
        "Utilitaires",
        "Capture d’écran Windows, souvent liée au raccourci Win+Maj+S.",
        &["Microsoft.ScreenSketch"],
        false,
    ),
    app(
        "terminal",
        "Windows Terminal",
        "Développement",
        "Terminal moderne de Windows. À conserver si vous l’utilisez comme terminal par défaut.",
        &["Microsoft.WindowsTerminal"],
        false,
    ),
    app(
        "media-player",
        "Lecteur multimédia",
        "Multimédia",
        "Lecteur audio et vidéo Windows ; le retrait peut modifier les associations de fichiers.",
        &["Microsoft.ZuneMusic"],
        false,
    ),
    app(
        "movies-tv",
        "Films et TV",
        "Multimédia",
        "Ancienne application Films et TV.",
        &["Microsoft.ZuneVideo"],
        true,
    ),
    app(
        "sticky-notes",
        "Pense-bêtes",
        "Productivité",
        "Notes autocollantes synchronisées avec le compte Microsoft.",
        &["Microsoft.MicrosoftStickyNotes"],
        false,
    ),
    app(
        "xbox-app",
        "Xbox",
        "Jeux",
        "Application Xbox et accès Game Pass. Le retrait peut gêner l’installation ou le lancement des jeux Xbox.",
        &["Microsoft.GamingApp", "Microsoft.XboxApp"],
        false,
    ),
    app(
        "xbox-game-bar",
        "Xbox Game Bar",
        "Jeux",
        "Barre de jeu et capture Win+G.",
        &["Microsoft.XboxGamingOverlay", "Microsoft.XboxGameOverlay"],
        false,
    ),
    app(
        "xbox-identity",
        "Xbox Identity Provider",
        "Jeux",
        "Fournisseur d’identité Xbox ; son retrait peut casser la connexion Xbox Live dans des jeux.",
        &["Microsoft.XboxIdentityProvider"],
        false,
    ),
    app(
        "xbox-speech",
        "Xbox Speech To Text Overlay",
        "Jeux",
        "Composant de transcription Xbox.",
        &["Microsoft.XboxSpeechToTextOverlay"],
        false,
    ),
    app(
        "xbox-tcui",
        "Xbox TCUI",
        "Jeux",
        "Composant d’interface Xbox utilisé par certains jeux et services Xbox.",
        &["Microsoft.Xbox.TCUI"],
        false,
    ),
    app(
        "spotify",
        "Spotify",
        "Applications tierces",
        "Application Spotify du Microsoft Store ; la version téléchargée sur le site Spotify est distincte.",
        &["SpotifyAB.SpotifyMusic"],
        true,
    ),
    app(
        "netflix",
        "Netflix",
        "Applications tierces",
        "Application Netflix du Microsoft Store.",
        &["4DF9E0F8.Netflix"],
        true,
    ),
    app(
        "tiktok",
        "TikTok",
        "Applications tierces",
        "Application TikTok du Microsoft Store.",
        &["BytedancePte.Ltd.TikTok", "TikTok.TikTok"],
        true,
    ),
    app(
        "facebook",
        "Facebook",
        "Applications tierces",
        "Application Facebook du Microsoft Store.",
        &["FACEBOOK.FACEBOOK", "Facebook.Facebook", "FACEBOOK.317180B0BB486"],
        true,
    ),
    app(
        "instagram",
        "Instagram",
        "Applications tierces",
        "Application Instagram du Microsoft Store.",
        &["Facebook.Instagram", "Facebook.InstagramBeta", "Instagram.Instagram"],
        true,
    ),
    app(
        "amazon",
        "Amazon",
        "Applications tierces",
        "Application Amazon du Microsoft Store.",
        &["Amazon.com.Amazon"],
        true,
    ),
    app(
        "candy-crush",
        "Candy Crush",
        "Jeux",
        "Applications Candy Crush installées par le Microsoft Store ou le fabricant.",
        &["king.com.CandyCrushSaga", "king.com.CandyCrushSodaSaga", "king.com.CandyCrushFriends"],
        true,
    ),
    app(
        "disney",
        "Disney Magic Kingdoms",
        "Jeux",
        "Jeu parfois préinstallé par le fabricant.",
        &["DisneyMagicKingdoms"],
        true,
    ),
    app(
        "bing-finance",
        "MSN Finance",
        "Microsoft",
        "Ancienne application financière MSN, rarement présente sur les Windows récents.",
        &["Microsoft.BingFinance"],
        true,
    ),
    app(
        "bing-food-drink",
        "MSN Cuisine et boissons",
        "Microsoft",
        "Ancienne application de recettes et d’actualités culinaires.",
        &["Microsoft.BingFoodAndDrink"],
        true,
    ),
    app(
        "bing-health-fitness",
        "MSN Santé et fitness",
        "Microsoft",
        "Ancienne application de suivi santé et d’actualités sportives.",
        &["Microsoft.BingHealthAndFitness"],
        true,
    ),
    app(
        "bing-sports",
        "MSN Sports",
        "Microsoft",
        "Ancienne application d’actualités et de résultats sportifs.",
        &["Microsoft.BingSports"],
        true,
    ),
    app(
        "bing-translator",
        "Microsoft Traducteur",
        "Microsoft",
        "Ancienne application Traducteur du Microsoft Store.",
        &["Microsoft.BingTranslator"],
        true,
    ),
    app(
        "bing-travel",
        "MSN Voyages",
        "Microsoft",
        "Ancienne application MSN de planification de voyages.",
        &["Microsoft.BingTravel"],
        true,
    ),
    app(
        "copilot-ai-hub",
        "Hub IA Copilot+",
        "Intelligence artificielle",
        "Application d’exploration des fonctions IA sur certains PC Copilot+.",
        &["Microsoft.Windows.AIHub"],
        true,
    ),
    app(
        "pc-manager",
        "Microsoft PC Manager",
        "Utilitaires",
        "Outil Microsoft de nettoyage et d’optimisation, souvent préinstallé par certains fabricants.",
        &["Microsoft.PCManager", "Microsoft.MicrosoftPCManager"],
        true,
    ),
    app(
        "3d-builder",
        "3D Builder",
        "Création",
        "Ancienne application Microsoft de modélisation 3D.",
        &["Microsoft.3DBuilder"],
        true,
    ),
    app(
        "microsoft-journal",
        "Microsoft Journal",
        "Productivité",
        "Application de prise de notes manuscrites et de dessin au stylet.",
        &["Microsoft.MicrosoftJournal"],
        true,
    ),
    app(
        "mobile-plans",
        "Forfaits mobiles",
        "Communication",
        "Configuration de forfaits de données mobiles sur les PC compatibles.",
        &["Microsoft.OneConnect"],
        true,
    ),
    app(
        "m365-companions",
        "Compagnons Microsoft 365",
        "Productivité",
        "Raccourcis de la barre des tâches vers les calendriers, contacts et fichiers Microsoft 365.",
        &["Microsoft.M365Companions"],
        false,
    ),
    app(
        "office-store-stubs",
        "Raccourcis Office du Store",
        "Productivité",
        "Applications Store Word, Excel et PowerPoint. Les installations Office classiques ne sont pas concernées.",
        &["Microsoft.Office.Word", "Microsoft.Office.Excel", "Microsoft.Office.PowerPoint"],
        false,
    ),
    app(
        "windows-backup",
        "Sauvegarde Windows",
        "Système",
        "Application de sauvegarde et de restauration des paramètres Windows.",
        &["Microsoft.WindowsBackup"],
        false,
    ),
    app(
        "secure-assessment-browser",
        "Navigateur d’évaluation sécurisée",
        "Éducation",
        "Navigateur de verrouillage utilisé pour les examens numériques dans certains établissements.",
        &["Microsoft.Windows.SecureAssessmentBrowser"],
        false,
    ),
    app(
        "windows-365",
        "Windows App / Windows 365",
        "Productivité",
        "Client de connexion aux PC distants et aux PC Cloud Windows 365.",
        &["MicrosoftCorporationII.Windows365"],
        false,
    ),
    app(
        "remote-desktop-store",
        "Bureau à distance (Store)",
        "Communication",
        "Ancienne application Microsoft Store de bureau à distance ; le client Windows intégré est distinct.",
        &["Microsoft.RemoteDesktop"],
        false,
    ),
    app(
        "surface-hub",
        "Microsoft Surface Hub",
        "Fabricant",
        "Outils de configuration et d’assistance pour les appareils Surface compatibles.",
        &["Microsoft.SurfaceHub"],
        false,
    ),
    app(
        "widgets-platform",
        "Widgets et expérience web Windows",
        "Windows",
        "Composants de Widgets et de contenu web Windows. Leur retrait désactive ces fonctions et peut modifier l’expérience du menu Démarrer.",
        &[
            "Microsoft.StartExperiencesApp",
            "MicrosoftWindows.Client.WebExperience",
            "Microsoft.WidgetsPlatformRuntime",
        ],
        false,
    ),
    app(
        "support-diagnostic-tool",
        "Outil de diagnostic du support Microsoft",
        "Système",
        "Composant utilisé par certains flux de support et de diagnostic Microsoft.",
        &["MicrosoftCorporationII.MicrosoftSupportDiagnosticTool"],
        false,
    ),
    app(
        "acg-player",
        "ACG Player",
        "Multimédia",
        "Lecteur audio et vidéo tiers avec sous-titres et diffusion DLNA.",
        &["ACGMediaPlayer"],
        true,
    ),
    app(
        "actipro-apps",
        "Applications Actipro / Code Writer",
        "Développement",
        "Applications Actipro, dont l’éditeur de code Code Writer.",
        &["ActiproSoftwareLLC"],
        true,
    ),
    app(
        "adobe-express-photos",
        "Adobe Express Photos",
        "Création",
        "Ancienne application Adobe de retouche photo et d’annotation de captures d’écran.",
        &["AdobeSystemsIncorporated.AdobePhotoshopExpress"],
        false,
    ),
    app(
        "amazon-prime-video",
        "Amazon Prime Video",
        "Multimédia",
        "Application de diffusion vidéo Prime Video du Microsoft Store.",
        &["AmazonVideo.PrimeVideo"],
        true,
    ),
    app(
        "asphalt-8",
        "Asphalt 8: Airborne",
        "Jeux",
        "Jeu de course parfois préinstallé par Windows ou le fabricant.",
        &["Asphalt8Airborne"],
        true,
    ),
    app(
        "autodesk-sketchbook",
        "Autodesk SketchBook",
        "Création",
        "Ancienne application Autodesk de dessin et de croquis.",
        &["AutodeskSketchBook"],
        true,
    ),
    app(
        "caesars-casino",
        "Caesars Casino Slots",
        "Jeux",
        "Jeu de machines à sous promotionnel.",
        &["CaesarsSlotsFreeCasino"],
        true,
    ),
    app(
        "cooking-fever",
        "Cooking Fever",
        "Jeux",
        "Jeu de gestion de restaurant parfois préinstallé.",
        &["COOKINGFEVER"],
        true,
    ),
    app(
        "cyberlink-media-suite",
        "CyberLink Media Suite",
        "Multimédia",
        "Suite multimédia CyberLink parfois fournie par le fabricant du PC.",
        &["CyberLinkMediaSuiteEssentials"],
        true,
    ),
    app(
        "disney-plus",
        "Disney+",
        "Multimédia",
        "Application Disney+ parfois préinstallée sur certains PC Windows.",
        &["Disney.37853FC22B2CE"],
        true,
    ),
    app(
        "drawboard-pdf",
        "Drawboard PDF",
        "Productivité",
        "Application de lecture, d’annotation et d’édition de PDF.",
        &["DrawboardPDF"],
        true,
    ),
    app(
        "duolingo",
        "Duolingo",
        "Applications tierces",
        "Application d’apprentissage des langues.",
        &["Duolingo-LearnLanguagesforFree"],
        true,
    ),
    app(
        "farmville-2",
        "FarmVille 2: Country Escape",
        "Jeux",
        "Jeu de simulation agricole parfois préinstallé.",
        &["FarmVille2CountryEscape"],
        true,
    ),
    app(
        "flipboard",
        "Flipboard",
        "Applications tierces",
        "Agrégateur d’actualités et de contenus sociaux.",
        &["Flipboard"],
        true,
    ),
    app(
        "hidden-city",
        "Hidden City",
        "Jeux",
        "Jeu d’objets cachés parfois préinstallé.",
        &["HiddenCity"],
        true,
    ),
    app(
        "hulu",
        "Hulu",
        "Multimédia",
        "Application de diffusion vidéo Hulu du Microsoft Store.",
        &["HULULLC.HULUPLUS"],
        true,
    ),
    app(
        "iheart-radio",
        "iHeartRadio",
        "Multimédia",
        "Application de diffusion de radios, musique et podcasts.",
        &["iHeartRadio"],
        true,
    ),
    app(
        "bubble-witch-3",
        "Bubble Witch 3 Saga",
        "Jeux",
        "Jeu de puzzle parfois préinstallé avec Windows.",
        &["king.com.BubbleWitch3Saga"],
        true,
    ),
    app(
        "linkedin",
        "LinkedIn",
        "Applications tierces",
        "Application Appx du réseau social professionnel LinkedIn.",
        &["7EE7776C.LinkedInforWindows"],
        true,
    ),
    app(
        "march-of-empires",
        "March of Empires",
        "Jeux",
        "Jeu de stratégie parfois préinstallé.",
        &["MarchofEmpires"],
        true,
    ),
    app(
        "nyt-crossword",
        "NYT Crossword",
        "Jeux",
        "Application de mots croisés du New York Times.",
        &["NYTCrossword"],
        true,
    ),
    app(
        "one-calendar",
        "One Calendar",
        "Productivité",
        "Application tierce de gestion de calendriers.",
        &["OneCalendar"],
        true,
    ),
    app(
        "pandora",
        "Pandora",
        "Multimédia",
        "Application de diffusion musicale Pandora.",
        &["PandoraMediaInc"],
        true,
    ),
    app(
        "phototastic-collage",
        "Phototastic Collage",
        "Création",
        "Application de création de collages photo.",
        &["PhototasticCollage"],
        true,
    ),
    app(
        "picsart-photo-studio",
        "Picsart Photo Studio",
        "Création",
        "Application tierce de retouche et de création photo.",
        &["PicsArt-PhotoStudio"],
        true,
    ),
    app(
        "polarr-photo-editor",
        "Polarr Photo Editor",
        "Création",
        "Application tierce de retouche photo.",
        &["PolarrPhotoEditorAcademicEdition"],
        true,
    ),
    app(
        "royal-revolt",
        "Royal Revolt",
        "Jeux",
        "Jeu de stratégie parfois préinstallé.",
        &["flaregamesGmbH.RoyalRevolt"],
        true,
    ),
    app(
        "samsung-live-wallpaper",
        "Samsung Live Wallpaper",
        "Fabricant",
        "Application Samsung de fonds d’écran fixes et animés.",
        &["Sidia.LiveWallpaper"],
        true,
    ),
    app(
        "sling-tv",
        "Sling TV",
        "Multimédia",
        "Application de diffusion de télévision en direct.",
        &["SlingTV"],
        true,
    ),
    app(
        "tunein-radio",
        "TuneIn Radio",
        "Multimédia",
        "Application de diffusion de radios et d’actualités.",
        &["TuneInRadio"],
        true,
    ),
    app(
        "winzip-universal",
        "WinZip Universal",
        "Utilitaires",
        "Version UWP de WinZip ; les installations Win32 ne sont pas concernées.",
        &["WinZipUniversal"],
        true,
    ),
    app(
        "oem-hp-omen",
        "HP OMEN Gaming Hub",
        "Applications OEM",
        "Centre HP OMEN de suivi des performances et de réglage des appareils gaming.",
        &["AD2F1837.OMENCommandCenter"],
        false,
    ),
    app(
        "oem-acer-care-center",
        "Acer Care Center",
        "Applications OEM",
        "Informations, diagnostics et maintenance des PC Acer.",
        &["AcerIncorporated.AcerCareCenterS"],
        false,
    ),
    app(
        "oem-asus-myasus",
        "MyASUS",
        "Applications OEM",
        "Réglages, diagnostics et assistance ASUS ; peut contrôler la batterie et les ventilateurs.",
        &["B9ECED6F.ASUSPCAssistant"],
        false,
    ),
    app(
        "oem-asus-glidex",
        "ASUS GlideX",
        "Applications OEM",
        "Partage d’écran et transfert de fichiers entre appareils ASUS.",
        &["B9ECED6F.Glidex"],
        false,
    ),
    app(
        "oem-samsung-quick-share",
        "Samsung Quick Share",
        "Applications OEM",
        "Partage de fichiers Samsung avec les appareils à proximité.",
        &["SAMSUNGELECTRONICSCoLtd.SamsungQuickShare"],
        false,
    ),
    app(
        "oem-msi-center",
        "MSI Center",
        "Applications OEM",
        "Réglages et suivi des performances sur les PC MSI.",
        &["9426MICRO-STARINTERNATION.MSICenter"],
        false,
    ),
    app(
        "oem-samsung-gallery",
        "Samsung Gallery",
        "Applications OEM",
        "Galerie de photos et de vidéos Samsung.",
        &["SAMSUNGELECTRONICSCO.LTD.PCGallery"],
        false,
    ),
    app(
        "oem-samsung-flow",
        "Samsung Flow",
        "Applications OEM",
        "Connexion entre PC Samsung et téléphone : fichiers, notifications et synchronisation.",
        &["SAMSUNGELECTRONICSCoLtd.SamsungFlux"],
        false,
    ),
    app(
        "oem-samsung-notes",
        "Samsung Notes",
        "Applications OEM",
        "Notes, écriture manuscrite et annotation de PDF sur les appareils Galaxy compatibles.",
        &["SAMSUNGELECTRONICSCoLtd.SamsungNotes"],
        false,
    ),
    app(
        "oem-asus-screenxpert",
        "ASUS ScreenXpert",
        "Applications OEM",
        "Gestion des fenêtres et commandes ScreenPad sur certains PC ASUS.",
        &["B9ECED6F.ScreenPadMaster"],
        false,
    ),
    app(
        "oem-samsung-studio",
        "Samsung Studio",
        "Applications OEM",
        "Application Samsung de montage vidéo.",
        &["SAMSUNGELECTRONICSCO.LTD.SamsungStudio"],
        false,
    ),
    app(
        "oem-samsung-screen-recorder",
        "Samsung Screen Recorder",
        "Applications OEM",
        "Enregistrement de l’écran et de la webcam sur certains Galaxy Book.",
        &["SAMSUNGELECTRONICSCO.LTD.SamsungScreenRecording"],
        false,
    ),
    app(
        "oem-samsung-bixby",
        "Samsung Bixby",
        "Applications OEM",
        "Commandes vocales Samsung pour les applications, fichiers et réglages Galaxy Book.",
        &["SAMSUNGELECTRONICSCO.LTD.Bixby"],
        false,
    ),
    app(
        "oem-samsung-galaxy-book-experience",
        "Samsung Galaxy Book Experience",
        "Applications OEM",
        "Lanceur d’applications et guides des fonctions Galaxy Book.",
        &["SAMSUNGELECTRONICSCO.LTD.SamsungWelcome"],
        false,
    ),
    app(
        "oem-samsung-smartthings",
        "Samsung SmartThings",
        "Applications OEM",
        "Connexion et contrôle des appareils domotiques Samsung.",
        &["SAMSUNGELECTRONICSCO.LTD.SmartThingsWindows"],
        false,
    ),
    app(
        "oem-samsung-multi-control",
        "Samsung Multi Control",
        "Applications OEM",
        "Partage du clavier et de la souris avec des appareils Galaxy compatibles.",
        &["SAMSUNGELECTRONICSCoLtd.MultiControl"],
        false,
    ),
    app(
        "oem-samsung-second-screen",
        "Samsung Second Screen",
        "Applications OEM",
        "Utilisation d’une tablette Galaxy compatible comme écran supplémentaire.",
        &["SAMSUNGELECTRONICSCoLtd.SecondScreen"],
        false,
    ),
    app(
        "oem-samsung-penup",
        "Samsung PENUP",
        "Applications OEM",
        "Application Samsung de dessin et de coloriage.",
        &["SAMSUNGELECTRONICSCO.LTD.PENUP"],
        false,
    ),
    app(
        "oem-msi-center-pro",
        "MSI Center Pro",
        "Applications OEM",
        "Réglages, diagnostics et optimisation des PC professionnels MSI.",
        &["9426MICRO-STARINTERNATION.BusinessCenter"],
        false,
    ),
    app(
        "oem-acer-registration",
        "Acer Product Registration",
        "Applications OEM",
        "Application d’enregistrement des produits Acer.",
        &["AcerIncorporated.AcerRegistration"],
        false,
    ),
    app(
        "oem-lenovo-smart-appearance",
        "Lenovo Smart Appearance",
        "Applications OEM",
        "Effets vidéo et caméra Lenovo pour les appels vidéo.",
        &["E0469640.SmartAppearance"],
        false,
    ),
    app(
        "oem-lg-monitor-app",
        "LG Monitor App Installer",
        "Applications OEM",
        "Installe les utilitaires LG associés aux moniteurs compatibles.",
        &["LGElectronics.LGMonitorApp"],
        false,
    ),
    app(
        "oem-hp-ai-experience",
        "HP AI Experience Center",
        "Applications OEM",
        "Application HP présente sur certains PC HP avec fonctions IA.",
        &["AD2F1837.HPAIExperienceCenter"],
        false,
    ),
    app(
        "oem-hp-connected-music",
        "HP Connected Music",
        "Applications OEM",
        "Ancienne application HP pour la musique locale et les services de diffusion.",
        &["AD2F1837.HPConnectedMusic"],
        false,
    ),
    app(
        "oem-hp-connected-photo",
        "HP Connected Photo",
        "Applications OEM",
        "Ancienne application HP de synchronisation et de partage de photos.",
        &["AD2F1837.HPConnectedPhotopoweredbySnapfish"],
        false,
    ),
    app(
        "oem-hp-desktop-support",
        "HP Desktop Support Utilities",
        "Applications OEM",
        "Affiche le modèle, le numéro de série et les informations BIOS du PC HP.",
        &["AD2F1837.HPDesktopSupportUtilities"],
        false,
    ),
    app(
        "oem-hp-easy-clean",
        "HP Easy Clean",
        "Applications OEM",
        "Désactive temporairement les périphériques d’entrée pour nettoyer le PC.",
        &["AD2F1837.HPEasyClean"],
        false,
    ),
    app(
        "oem-hp-file-viewer",
        "HP File Viewer",
        "Applications OEM",
        "Visionneuse de fichiers HP ; les formats pris en charge ne sont pas confirmés.",
        &["AD2F1837.HPFileViewer"],
        false,
    ),
    app(
        "oem-hp-jumpstarts",
        "HP JumpStarts",
        "Applications OEM",
        "Configuration initiale, enregistrement et recommandations d’applications HP.",
        &["AD2F1837.HPJumpStarts"],
        false,
    ),
    app(
        "oem-hp-hardware-diagnostics",
        "HP PC Hardware Diagnostics",
        "Applications OEM",
        "Tests de diagnostic des composants HP, notamment de la mémoire et du stockage.",
        &["AD2F1837.HPPCHardwareDiagnosticsWindows"],
        false,
    ),
    app(
        "oem-hp-power-manager",
        "HP Power Manager",
        "Applications OEM",
        "Suivi de la batterie et réglage de la charge sur certains ordinateurs portables HP.",
        &["AD2F1837.HPPowerManager"],
        false,
    ),
    app(
        "oem-hp-smart",
        "HP Smart",
        "Applications OEM",
        "Impression, numérisation et gestion des imprimantes HP compatibles.",
        &["AD2F1837.HPPrinterControl"],
        false,
    ),
    app(
        "oem-hp-privacy-settings",
        "HP PC Privacy Settings",
        "Applications OEM",
        "Réglages de confidentialité des applications HP.",
        &["AD2F1837.HPPrivacySettings"],
        false,
    ),
    app(
        "oem-hp-quickdrop",
        "HP QuickDrop",
        "Applications OEM",
        "Ancien utilitaire HP de transfert rapide de fichiers entre appareils.",
        &["AD2F1837.HPQuickDrop"],
        false,
    ),
    app(
        "oem-hp-quicktouch",
        "HP QuickTouch",
        "Applications OEM",
        "Composant HP QuickTouch ; sa fonction précise dépend du modèle.",
        &["AD2F1837.HPQuickTouch"],
        false,
    ),
    app(
        "oem-hp-registration",
        "HP Registration",
        "Applications OEM",
        "Application HP d’enregistrement du produit.",
        &["AD2F1837.HPRegistration"],
        false,
    ),
    app(
        "oem-hp-support-assistant",
        "HP Support Assistant",
        "Applications OEM",
        "Assistance, mises à jour et dépannage HP.",
        &["AD2F1837.HPSupportAssistant"],
        false,
    ),
    app(
        "oem-hp-sure-shield-ai",
        "HP Sure Shield AI",
        "Applications OEM",
        "Utilitaire HP dont les fonctions dépendent du modèle.",
        &["AD2F1837.HPSureShieldAI"],
        false,
    ),
    app(
        "oem-hp-system-information",
        "HP System Information",
        "Applications OEM",
        "Affiche le modèle, le numéro de série et les informations BIOS du PC HP.",
        &["AD2F1837.HPSystemInformation"],
        false,
    ),
    app(
        "oem-hp-welcome",
        "HP Welcome",
        "Applications OEM",
        "Application d’accueil et d’assistance HP.",
        &["AD2F1837.HPWelcome"],
        false,
    ),
    app(
        "oem-hp-workwell",
        "HP WorkWell",
        "Applications OEM",
        "Anciennes notifications HP de pauses et de conseils de bien-être.",
        &["AD2F1837.HPWorkWell"],
        false,
    ),
    app(
        "oem-myhp",
        "myHP",
        "Applications OEM",
        "Réglages, assistance et fonctions d’imprimante sur certains appareils HP.",
        &["AD2F1837.myHP"],
        false,
    ),
    app(
        "oem-lenovo-vantage",
        "Lenovo Vantage",
        "Applications OEM",
        "Réglages, assistance et mises à jour Lenovo ; peut contrôler des fonctions matérielles.",
        &["E046963F.LenovoCompanion"],
        false,
    ),
    app(
        "oem-lenovo-vantage-service",
        "Lenovo Vantage Service",
        "Applications OEM",
        "Composant d’arrière-plan de Lenovo Vantage.",
        &["LenovoCompanyLimited.LenovoVantageService"],
        false,
    ),
    app(
        "oem-dell-supportassist",
        "Dell SupportAssist",
        "Applications OEM",
        "Assistance, diagnostics et mises à jour Dell.",
        &["DellInc.DellSupportAssistforPCs"],
        false,
    ),
    app(
        "oem-dell-digital-delivery",
        "Dell Digital Delivery",
        "Applications OEM",
        "Ancienne application Dell de récupération des logiciels achetés avec le PC.",
        &["DellInc.DellDigitalDelivery"],
        false,
    ),
    app(
        "oem-dell-mobile-connect",
        "Dell Mobile Connect",
        "Applications OEM",
        "Ancienne application Dell de connexion entre le téléphone et le PC.",
        &["DellInc.DellMobileConnect"],
        false,
    ),
    app(
        "whatsapp",
        "WhatsApp",
        "Messagerie et réseaux sociaux",
        "Application WhatsApp distribuée comme paquet Appx/MSIX du Microsoft Store.",
        &["5319275A.WhatsAppDesktop"],
        true,
    ),
    app(
        "adobe-express",
        "Adobe Express",
        "Photo et création",
        "Application Adobe Express distribuée comme paquet du Microsoft Store.",
        &["CreativeCloudExpress"],
        false,
    ),
];

const fn app(
    id: &'static str,
    name: &'static str,
    category: &'static str,
    description: &'static str,
    package_names: &'static [&'static str],
    selected_by_default: bool,
) -> DebloatApp {
    DebloatApp { id, name, category, description, package_names, selected_by_default }
}

#[derive(Clone, Debug)]
pub struct InstalledDebloatApp {
    pub catalog_id: String,
    pub name: String,
    pub version: String,
    pub non_removable: bool,
    pub framework: bool,
}

impl DebloatApp {
    pub fn installed_packages<'a>(
        &self,
        packages: &'a [InstalledDebloatApp],
    ) -> Vec<&'a InstalledDebloatApp> {
        packages.iter().filter(|package| package.catalog_id == self.id).collect()
    }

    pub fn can_remove(&self, packages: &[InstalledDebloatApp]) -> bool {
        let matches = self.installed_packages(packages);
        !matches.is_empty()
            && matches.iter().all(|package| !package.non_removable && !package.framework)
    }
}

#[derive(Debug)]
pub enum DebloatEvent {
    Inventory { packages: Vec<InstalledDebloatApp> },
    Progress { action: DebloatAction, current: usize, total: usize, name: String },
    Finished { action: DebloatAction, succeeded: usize, failed: usize, skipped: usize },
    Failed { action: DebloatAction, error: String },
}

pub struct DebloatTask {
    pub events: Receiver<DebloatEvent>,
}

impl DebloatTask {
    pub fn scan() -> Self {
        Self::spawn(DebloatAction::Scan, Vec::new())
    }

    pub fn remove(app_ids: Vec<String>) -> Self {
        Self::spawn(DebloatAction::Remove, app_ids)
    }

    pub fn repair() -> Self {
        Self::spawn(DebloatAction::Repair, Vec::new())
    }

    fn spawn(action: DebloatAction, app_ids: Vec<String>) -> Self {
        let (sender, events) = mpsc::channel();
        thread::spawn(move || {
            let result = match action {
                DebloatAction::Scan => scan_installed_packages().map(|packages| {
                    let _ = sender.send(DebloatEvent::Inventory { packages });
                    OperationCounts::default()
                }),
                DebloatAction::Remove => remove_packages(&app_ids, &sender),
                DebloatAction::Repair => repair_packages(&sender),
            };
            match result {
                Ok(counts) => {
                    let _ = sender.send(DebloatEvent::Finished {
                        action,
                        succeeded: counts.succeeded,
                        failed: counts.failed,
                        skipped: counts.skipped,
                    });
                }
                Err(error) => {
                    let _ = sender.send(DebloatEvent::Failed { action, error });
                }
            }
        });
        Self { events }
    }
}

#[derive(Default)]
struct OperationCounts {
    succeeded: usize,
    failed: usize,
    skipped: usize,
}

fn scan_installed_packages() -> Result<Vec<InstalledDebloatApp>, String> {
    let targets = APP_CATALOG
        .iter()
        .map(|app| {
            let names = app.package_names.iter().map(|name| ps_quote(name)).collect::<Vec<_>>();
            format!(
                "[pscustomobject]@{{ Id = {}; DisplayName = {}; Names = @({}) }}",
                ps_quote(app.id),
                ps_quote(app.name),
                names.join(", ")
            )
        })
        .collect::<Vec<_>>()
        .join(",\n    ");
    let script = format!(
        r#"
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
try {{
    $targets = @(
        {targets}
    )
    $installed = @(Get-AppxPackage -AllUsers -ErrorAction Stop)
    $startApps = @()
    if ($null -ne (Get-Command Get-StartApps -ErrorAction SilentlyContinue)) {{
        $startApps = @(Get-StartApps -ErrorAction SilentlyContinue)
    }}
    foreach ($target in $targets) {{
        $families = @($startApps | Where-Object {{ $_.Name -eq $target.DisplayName }} | ForEach-Object {{
            $appId = [string]$_.AppID
            $separator = $appId.IndexOf('!')
            if ($separator -gt 0) {{ $appId.Substring(0, $separator) }}
        }})
        $matches = @($installed | Where-Object {{ $target.Names -contains $_.Name -or $families -contains $_.PackageFamilyName }} | Group-Object PackageFullName | ForEach-Object {{ $_.Group[0] }})
        foreach ($package in $matches) {{
            $nonRemovable = if ($package.NonRemovable) {{ 1 }} else {{ 0 }}
            $framework = if ($package.IsFramework) {{ 1 }} else {{ 0 }}
            [Console]::Out.WriteLine(("APPX`t{{0}}`t{{1}}`t{{2}}`t{{3}}`t{{4}}" -f $target.Id, $package.Name, $package.Version, $nonRemovable, $framework))
        }}
    }}
}} catch {{
    [Console]::Error.WriteLine($_.Exception.Message)
    exit 1
}}
"#
    );
    let mut lines = Vec::new();
    run_powershell(&script, |line| lines.push(line.to_owned()))?;
    let mut packages = Vec::new();
    for line in lines {
        let mut fields = line.split('\t');
        if fields.next() != Some("APPX") {
            continue;
        }
        let (Some(catalog_id), Some(name), Some(version), Some(non_removable), Some(framework)) =
            (fields.next(), fields.next(), fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        if !APP_CATALOG.iter().any(|app| app.id == catalog_id) {
            continue;
        }
        packages.push(InstalledDebloatApp {
            catalog_id: catalog_id.to_owned(),
            name: name.to_owned(),
            version: version.to_owned(),
            non_removable: non_removable == "1",
            framework: framework == "1",
        });
    }
    Ok(packages)
}
fn remove_packages(
    app_ids: &[String],
    sender: &Sender<DebloatEvent>,
) -> Result<OperationCounts, String> {
    let targets = APP_CATALOG
        .iter()
        .filter(|app| app_ids.iter().any(|id| id.as_str() == app.id))
        .map(|app| {
            let names = app.package_names.iter().map(|name| ps_quote(name)).collect::<Vec<_>>();
            format!(
                "[pscustomobject]@{{ DisplayName = {}; Names = @({}) }}",
                ps_quote(app.name),
                names.join(", ")
            )
        })
        .collect::<Vec<_>>();
    if targets.is_empty() {
        return Err("Aucune application UWP reconnue n’est sélectionnée.".to_owned());
    }
    let script = format!(
        r#"
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
try {{
    $targets = @({})
    $wanted = @()
    $families = @()
    foreach ($target in $targets) {{
        $wanted += $target.Names
    }}
    $startApps = @()
    if ($null -ne (Get-Command Get-StartApps -ErrorAction SilentlyContinue)) {{
        $startApps = @(Get-StartApps -ErrorAction SilentlyContinue)
    }}
    foreach ($target in $targets) {{
        $families += @($startApps | Where-Object {{ $_.Name -eq $target.DisplayName }} | ForEach-Object {{
            $appId = [string]$_.AppID
            $separator = $appId.IndexOf('!')
            if ($separator -gt 0) {{ $appId.Substring(0, $separator) }}
        }})
    }}
    $installed = @(Get-AppxPackage -AllUsers -ErrorAction Stop)
    $packages = @($installed | Where-Object {{ $wanted -contains $_.Name -or $families -contains $_.PackageFamilyName }} | Group-Object PackageFullName | ForEach-Object {{ $_.Group[0] }})
    $total = $packages.Count
    $current = 0
    foreach ($package in $packages) {{
        $current++
        if ($package.NonRemovable -or $package.IsFramework) {{
            [Console]::Out.WriteLine(("RESULT`tSKIP`t{{0}}`t{{1}}`t{{2}}" -f $current, $total, $package.Name))
            continue
        }}
        try {{
            Remove-AppxPackage -Package $package.PackageFullName -AllUsers -ErrorAction Stop
            [Console]::Out.WriteLine(("RESULT`tOK`t{{0}}`t{{1}}`t{{2}}" -f $current, $total, $package.Name))
        }} catch {{
            [Console]::Out.WriteLine(("RESULT`tERROR`t{{0}}`t{{1}}`t{{2}}" -f $current, $total, $package.Name))
        }}
    }}
}} catch {{
    [Console]::Error.WriteLine($_.Exception.Message)
    exit 1
}}
"#,
        targets.join(", ")
    );
    collect_results(DebloatAction::Remove, sender, &script)
}
fn repair_packages(sender: &Sender<DebloatEvent>) -> Result<OperationCounts, String> {
    let script = r#"
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
try {
    $packages = @(Get-AppxPackage -AllUsers -ErrorAction Stop)
    $total = $packages.Count
    $current = 0
    foreach ($package in $packages) {
        $current++
        $location = [string]$package.InstallLocation
        if ([string]::IsNullOrWhiteSpace($location)) {
            [Console]::Out.WriteLine(("RESULT`tSKIP`t{0}`t{1}`t{2}" -f $current, $total, $package.Name))
            continue
        }
        $manifest = Join-Path -Path $location -ChildPath 'AppxManifest.xml'
        if (-not (Test-Path -LiteralPath $manifest)) {
            [Console]::Out.WriteLine(("RESULT`tSKIP`t{0}`t{1}`t{2}" -f $current, $total, $package.Name))
            continue
        }
        try {
            Add-AppxPackage -DisableDevelopmentMode -Register $manifest -ErrorAction Stop
            [Console]::Out.WriteLine(("RESULT`tOK`t{0}`t{1}`t{2}" -f $current, $total, $package.Name))
        } catch {
            [Console]::Out.WriteLine(("RESULT`tERROR`t{0}`t{1}`t{2}" -f $current, $total, $package.Name))
        }
    }
} catch {
    [Console]::Error.WriteLine($_.Exception.Message)
    exit 1
}
"#;
    collect_results(DebloatAction::Repair, sender, script)
}

fn collect_results(
    action: DebloatAction,
    sender: &Sender<DebloatEvent>,
    script: &str,
) -> Result<OperationCounts, String> {
    let mut counts = OperationCounts::default();
    run_powershell(script, |line| {
        let mut fields = line.split('\t');
        if fields.next() != Some("RESULT") {
            return;
        }
        let Some(result) = fields.next() else { return };
        let Some(current) = fields.next().and_then(|value| value.parse::<usize>().ok()) else {
            return;
        };
        let Some(total) = fields.next().and_then(|value| value.parse::<usize>().ok()) else {
            return;
        };
        let name = fields.next().unwrap_or("Appx").to_owned();
        match result {
            "OK" => counts.succeeded += 1,
            "ERROR" => counts.failed += 1,
            "SKIP" => counts.skipped += 1,
            _ => return,
        }
        let _ = sender.send(DebloatEvent::Progress { action, current, total, name });
    })?;
    Ok(counts)
}

fn run_powershell(script: &str, mut on_line: impl FnMut(&str)) -> Result<(), String> {
    let executable = std::env::var_os("SystemRoot")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from(r"C:\Windows"))
        .join("System32")
        .join("WindowsPowerShell")
        .join("v1.0")
        .join("powershell.exe");
    let mut command = Command::new(executable);
    command
        .args([
            "-NoLogo",
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            script,
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child =
        command.spawn().map_err(|error| format!("Démarrage de PowerShell impossible : {error}"))?;
    let stdout = child.stdout.take().ok_or_else(|| "Sortie PowerShell indisponible.".to_owned())?;
    let stderr =
        child.stderr.take().ok_or_else(|| "Erreurs PowerShell indisponibles.".to_owned())?;
    let stderr_reader = thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = BufReader::new(stderr).read_to_end(&mut bytes);
        bytes
    });
    let mut stdout_error = None;
    for line in BufReader::new(stdout).lines() {
        match line {
            Ok(line) => on_line(&line),
            Err(error) => {
                stdout_error = Some(error.to_string());
                break;
            }
        }
    }
    let status =
        child.wait().map_err(|error| format!("Attente de PowerShell impossible : {error}"))?;
    let stderr = stderr_reader.join().unwrap_or_default();
    if let Some(error) = stdout_error {
        return Err(format!("Lecture de la réponse PowerShell impossible : {error}"));
    }
    if !status.success() {
        let error = decode_windows_output(&stderr)
            .unwrap_or_else(|_| String::from_utf8_lossy(&stderr).into_owned());
        return Err(if error.trim().is_empty() {
            format!("PowerShell a renvoyé le code {}.", status.code().unwrap_or(1))
        } else {
            error.trim().to_owned()
        });
    }
    Ok(())
}

fn ps_quote(value: &str) -> String {
    let mut quoted = String::from("'");
    for ch in value.chars() {
        quoted.push(ch);
        if matches!(ch, '\'' | '\u{2018}' | '\u{2019}' | '\u{201a}' | '\u{201b}') {
            quoted.push(ch);
        }
    }
    quoted.push('\'');
    quoted
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn catalog_literals_are_parsed_and_preserved_by_powershell() {
        let mut script = String::new();
        for (index, app) in APP_CATALOG.iter().enumerate() {
            let expected =
                app.name.encode_utf16().map(|unit| unit.to_string()).collect::<Vec<_>>().join(",");
            script.push_str(&format!(
                "if (([string]{}).Length -ne {} -or (([string]{}).ToCharArray() | ForEach-Object {{ [int]$_ }}) -join ',' -ne '{}') {{ exit 1 }}\n",
                ps_quote(app.name), app.name.encode_utf16().count(), ps_quote(app.name), expected
            ));
            if index % 10 == 9 {
                run_powershell(&script, |_| {})
                    .expect("les noms du catalogue doivent être interprétés correctement");
                script.clear();
            }
        }
        run_powershell(&script, |_| {})
            .expect("les noms du catalogue doivent être interprétés correctement");
    }
}
