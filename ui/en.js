// French or English: the one chosen here, else the system's. The French text is the key.
// `{0}` stands for a name or a number, so the sentences written by the app (src-tauri) are covered too.
const EN = {
  // Welcome
  "Bienvenue au nid": "Welcome to the nest",
  "Ici, tes Poks sortent du navigateur : ils peuvent travailler sur ton ordinateur, avec les limites que tu choisis.": "Here your Poks leave the browser: they can work on your computer, within the limits you choose.",
  "C’est parti": "Let’s go",
  "Où vit ta bande ?": "Where does your crew live?",
  "L’adresse de ton instance Open-Pokko, celle que tu ouvres dans ton navigateur.": "The address of your Open-Pokko, the one you open in your browser.",
  "Adresse": "Address",
  "Continuer": "Continue",
  "Retour": "Back",
  "C’est bien toi ?": "Is it really you?",
  "Les mêmes identifiants que sur le web, pour": "The same details as on the web, for",
  "E-mail": "Email",
  "Mot de passe": "Password",
  "Nom de cet ordinateur": "Name of this computer",
  "Me connecter": "Sign in",
  "Jusqu’où peuvent-ils aller ?": "How far can they go?",
  "Tu pourras changer d’avis à tout moment.": "You can change your mind at any time.",
  "Le nid est prêt": "The nest is ready",
  "Active l’ordinateur": "Turn the computer on",
  "Dans le carnet de chaque Pok qui doit y travailler.": "In the notebook of each Pok that should work on it.",
  "Reviens quand tu veux": "Come back any time",
  "Avec l’icône d’ordinateur en bas à gauche, ou": "With the laptop icon at the bottom left, or",
  "Rejoindre la bande": "Join the crew",

  // Settings
  "Retourner à Open-Pokko": "Back to Open-Pokko",
  "Ce que tes Poks peuvent faire ici": "What your Poks may do here",
  "Ce que tu leur prêtes": "What you lend them",
  "Navigateur": "Browser",
  "Une fenêtre à part que tes Poks pilotent sous tes yeux, sans tes comptes ni tes mots de passe.": "A separate window your Poks drive while you watch, without your accounts or passwords.",
  "Connecter mes comptes": "Sign in to my accounts",
  "Ouvre leur navigateur : connecte-toi aux sites que tu veux leur confier, puis ferme la fenêtre. Ils s’en souviendront.": "Opens their browser: sign in to the sites you want to trust them with, then close the window. They will remember.",
  "Souris et clavier": "Mouse and keyboard",
  "Tes Poks voient ton écran et le pilotent. Les captures partent chez ton fournisseur d’IA.": "Your Poks see your screen and control it. Screenshots go to your AI provider.",
  "Contrôle à distance": "Remote control",
  "Taper des commandes depuis le web.": "Type commands from the web.",
  "Sur cet ordinateur": "On this computer",
  "Le nid se réveille": "The nest is waking up",
  "Sur ton Tailscale": "On your Tailscale",
  "Lancer au démarrage": "Start with the computer",
  "Pokko Nest démarre avec l’ordinateur, discrètement près de l’horloge. Fermer sa fenêtre le laisse tourner ; « Quitter » l’arrête.": "Pokko Nest starts with the computer, quietly near the clock. Closing its window keeps it running; “Quit” stops it.",

  // Tray and notifications
  "Ouvrir Pokko Nest": "Open Pokko Nest",
  "Quitter": "Quit",
  "Mode : {0}": "Mode: {0}",
  "Rechercher une mise à jour": "Check for updates",
  "Mettre à jour vers {0}": "Update to {0}",
  "Mise à jour": "Update",
  "Mettre à jour": "Update",
  "Plus tard": "Later",
  "Ouvrir la page": "Open the page",
  "Pokko Nest {0} est disponible (tu as la {1}).": "Pokko Nest {0} is out (you have {1}).",
  "Nest redémarre tout seul une fois installé.": "Nest restarts by itself once it is installed.",
  "Télécharge-la depuis la page des versions.": "Download it from the releases page.",
  "Pokko Nest est à jour ({0}).": "Pokko Nest is up to date ({0}).",
  "Impossible de chercher une mise à jour : {0}": "Could not check for updates: {0}",
  "La mise à jour a échoué : {0}": "The update failed: {0}",
  "En pause": "Paused",
  "{0} te demande une autorisation": "{0} asks for your permission",
  "{0} a besoin de toi": "{0} needs you",
  "Fais-le dans la fenêtre du navigateur, puis clique sur « C’est fait » dans la conversation.": "Do it in the browser window, then click “Done” in the conversation.",
  "Activité": "Activity",
  "Ce qui s’est passé": "What happened",
  "Déconnecter cet ordinateur": "Disconnect this computer",
  "Annuler": "Cancel",
  "Demander": "Ask",
  "Sans limite": "No limits",
  "Ils regardent et proposent, sans rien changer.": "They look and suggest, without changing anything.",
  "Ils te demandent avant chaque action.": "They ask you before every action.",
  "Ils avancent seuls et demandent si c’est risqué.": "They work alone and ask when it’s risky.",
  "Ils font tout sans rien demander.": "They do everything without asking.",
  "Passer en Sans limite ?": "Switch to No limits?",
  "Un Pok pourra tout faire sur cet ordinateur sans te demander, même tout effacer.": "A Pok will be able to do anything on this computer without asking, even erase everything.",
  "Tout autoriser": "Allow everything",
  "En pause, plus rien ne s’exécute": "Paused, nothing runs",
  "Connecté": "Connected",
  "Reconnexion…": "Reconnecting…",
  "Reprendre": "Resume",
  "Mettre en pause": "Pause",
  "Rien pour l’instant. Chaque action de tes Poks s’affichera ici.": "Nothing yet. Everything your Poks do will show up here.",
  "Déconnecter cet ordinateur ?": "Disconnect this computer?",
  "Tes Poks ne pourront plus y travailler. Il faudra te reconnecter pour revenir.": "Your Poks will no longer be able to work on it. You will have to sign in again to come back.",
  "Déconnecter": "Disconnect",

  // Errors
  "Refusé.": "Refused.",
  "Réglages non enregistrés : {0}": "Settings not saved: {0}",
  "Cette adresse n'est pas valide.": "This address isn’t valid.",
  "Adresse invalide.": "Invalid address.",
  "Utilise une adresse en https:// : en http, ton mot de passe circulerait en clair.": "Use an https:// address: over http, your password would travel in the clear.",
  "Personne ne répond à cette adresse ({0}).": "No one answers at this address ({0}).",
  "Cette adresse répond, mais ce n'est pas Open-Pokko.": "This address answers, but it isn’t Open-Pokko.",
  "Serveur injoignable ({0}).": "Server unreachable ({0}).",
  "Le serveur a répondu {0}. Est-il à jour ?": "The server answered {0}. Is it up to date?",
  "Réponse inattendue du serveur. Est-il à jour ?": "Unexpected answer from the server. Is it up to date?",
  "E-mail ou mot de passe incorrect.": "Wrong email or password.",
  "Trop d'essais, attends une minute.": "Too many attempts, wait a minute.",
  "Cet ordinateur a été retiré. Reconnecte-le.": "This computer was removed. Connect it again.",
  "Le navigateur n'est pas encore disponible sous Windows.": "The browser isn’t available on Windows yet.",
  "Le navigateur n'est pas encore disponible sur ce système.": "The browser isn’t available on this system yet.",
  "Aucun navigateur compatible : installe Chromium, Chrome, Brave ou Edge.": "No compatible browser: install Chromium, Chrome, Brave or Edge.",
  "Active d'abord le navigateur.": "Turn the browser on first.",
  "Le navigateur ne démarre pas : {0}": "The browser won’t start: {0}",
  "La fenêtre de connexion est ouverte : ferme-la pour que je continue.": "The sign-in window is open: close it so I can carry on.",
  "Le système n'a pas donné la main : {0}": "The system didn’t give control: {0}",
  "Choisis un écran à partager.": "Choose a screen to share.",
  "Le système n'a pas donné la taille de l'écran.": "The system didn’t give the size of the screen.",
  "La souris et le clavier ne sont pas encore disponibles sur ce système.": "Mouse and keyboard aren’t available on this system yet.",
  "Le lancement au démarrage n'a pas pu changer : {0}": "Starting with the computer couldn’t be changed: {0}",
  "Cette action est réservée aux Poks.": "Only Poks can do this.",
  "Pour lire l'écran en texte, installe Tesseract sur cet ordinateur (paquet « tesseract » et sa langue, ex. « tesseract-data-fra » ou « tesseract-ocr-fra »), puis réessaie.": "To read the screen as text, install Tesseract on this computer (the “tesseract” package and its language, e.g. “tesseract-data-eng” or “tesseract-ocr-eng”), then try again.",
  "Capture illisible : {0}": "Unreadable screenshot: {0}",
  "Lecture de l'écran impossible : {0}": "Can’t read the screen: {0}",
  "« {0} » n'est pas à l'écran. Textes visibles : {1}": "“{0}” isn’t on the screen. Visible text: {1}",
  "« {0} » n'apparaît que {1} fois.": "“{0}” only appears {1} times.",
  "Il manque le texte sur lequel cliquer.": "The text to click on is missing.",
  "action : open, focus, close ou list.": "action: open, focus, close or list.",
  "Il faut le nom de l'application, ex. firefox.": "The name of the application is needed, e.g. firefox.",
  "Aucune application « {0} » sur cet ordinateur. Installées, entre autres : {1}.": "No “{0}” application on this computer. Installed, among others: {1}.",
  "Aucune application « {0} » sur cet ordinateur.": "No “{0}” application on this computer.",
  "Aucune application « {0} » ouverte.": "No “{0}” application is open.",
  "« {0} » ne s'est pas ouvert.": "“{0}” didn’t open.",
  "Aucune fenêtre « {0} » ouverte.": "No “{0}” window is open.",
  "Sur ce bureau, je ne sais pas fermer une fenêtre. Demande à l'utilisateur de la fermer.": "On this desktop I can’t close a window. Ask the user to close it.",
  "Sur macOS, la liste des fenêtres n'est pas encore disponible. Ouvre l'application par son nom.": "On macOS, the list of windows isn’t available yet. Open the application by its name.",
  "Ouvrir une application par son nom n'est pas encore disponible sur ce système.": "Opening an application by its name isn’t available on this system yet.",
  "Fichier introuvable : {0}": "File not found: {0}",
  "Fichier illisible.": "Unreadable file.",
  "Fichier trop gros (25 Mo au maximum).": "File too big (25 MB at most).",
  "Ce n'est pas un fichier.": "This isn’t a file.",
  "Aucun fichier dans Téléchargements. Clique d'abord sur le lien de téléchargement de la page.": "No file in Downloads. Click the download link of the page first.",
  "Il faut le chemin d'un fichier de cet ordinateur, ex. ~/Documents/cv.pdf.": "The path of a file on this computer is needed, e.g. ~/Documents/cv.pdf.",
  "Cet élément n'est pas un champ de fichier : cherche celui qui dit « Parcourir », « Choisir un fichier » ou « Joindre ».": "This item isn’t a file field: look for the one that says “Browse”, “Choose file” or “Attach”.",
  "Donne au moins un champ : { \"Nom\": \"Dupont\" }.": "Give at least one field: { \"Name\": \"Smith\" }.",
  "La page a changé depuis la demande : relis-la.": "The page changed since the request: read it again.",

  // Activity
  "Toi": "You",
  "Un Pok": "A Pok",
  "Capture d'écran": "Screenshot",
  "Parcourir {0}": "Browse {0}",
  "Lire {0}": "Read {0}",
  "Écrire {0}": "Write {0}",
  "Ouvrir {0}": "Open {0}",
  "Clic en {0}, {1}": "Click at {0}, {1}",
  "Saisie de {0} caractères": "Typed {0} characters",
  "Raccourci clavier": "Keyboard shortcut",
  "Défilement vers le haut": "Scrolled up",
  "Défilement vers le bas": "Scrolled down",
  "Navigateur : ouvrir {0}": "Browser: open {0}",
  "Navigateur : lire la page": "Browser: read the page",
  "Navigateur : cliquer sur l'élément {0}": "Browser: click item {0}",
  "Navigateur : cliquer sur « {0} »": "Browser: click “{0}”",
  "Navigateur : écrire dans l'élément {0}": "Browser: type in item {0}",
  "Navigateur : écrire dans « {0} »": "Browser: type in “{0}”",
  "Navigateur : page précédente": "Browser: previous page",
  "Navigateur : te demande un coup de main": "Browser: asks you for a hand",
  "Navigateur : fermé": "Browser: closed",
  "Navigateur : fenêtre de connexion": "Browser: sign-in window",
  "Navigateur : remplir {0}": "Browser: fill in {0}",
  "Navigateur : joindre le fichier {0}": "Browser: attach the file {0}",
  "Écran : lire le texte": "Screen: read the text",
  "Écran : cliquer sur « {0} »": "Screen: click “{0}”",
  "Application : open {0}": "Application: open {0}",
  "Application : focus {0}": "Application: bring {0} forward",
  "Application : close {0}": "Application: close {0}",
  "Application : list ": "Application: list the windows",
  "Envoyer {0} dans la conversation": "Send {0} to the conversation",
  "Recevoir {0}": "Receive {0}",
  "Navigateur : {0}": "Browser: {0}",
};

const LANG = localStorage.getItem("lang") ?? (/^fr\b/i.test(navigator.language) ? "fr" : "en");
document.documentElement.lang = LANG;

// Sentences with a hole, the most precise first.
const PATTERNS = Object.keys(EN).filter((key) => key.includes("{0}")).sort((a, b) => b.length - a.length)
  .map((key) => [new RegExp(`^${key.replace(/[.*+?^$()|[\]\\]/g, "\\$&").replace(/\{\d\}/g, "([\\s\\S]+?)")}$`), EN[key]]);

function t(text) {
  if (LANG === "fr" || typeof text !== "string") return text;
  if (Object.hasOwn(EN, text)) return EN[text];
  for (const [pattern, to] of PATTERNS) {
    const found = text.match(pattern);
    if (found) return to.replace(/\{(\d)\}/g, (_, n) => found[Number(n) + 1]);
  }
  return text;
}

// The page itself is written in French.
function translatePage() {
  if (LANG === "fr") return;
  const walk = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
  while (walk.nextNode()) {
    const node = walk.currentNode, text = node.data.trim();
    if (Object.hasOwn(EN, text)) node.data = node.data.replace(text, () => EN[text]);
  }
  for (const element of document.querySelectorAll("[aria-label]")) element.setAttribute("aria-label", t(element.getAttribute("aria-label")));
}
