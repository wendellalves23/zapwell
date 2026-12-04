/* ZapWell landing page behavior. No dependencies, no network requests. */

(function () {
  'use strict';

  var messages = {
    en: {
      'meta.title': 'ZapWell: WhatsApp, native and fast.',
      'meta.description': 'A native WhatsApp client for Linux, macOS and Windows, built in Rust. Encrypted local archive, no browser engine, no telemetry. MIT licensed.',
      'meta.title404': 'Page not found | ZapWell',
      'meta.description404': 'The page you were looking for was not found on zapwell.systo.com.br.',
      'skip': 'Skip to content',
      'brand.home': 'ZapWell home',
      'nav.label': 'Primary',
      'nav.features': 'Features',
      'nav.screens': 'Screens',
      'nav.privacy': 'Privacy',
      'nav.download': 'Download',
      'nav.github': 'GitHub',
      'nav.githubAria': 'ZapWell on GitHub',
      'lang.label': 'Language',
      'lang.en': 'English',
      'lang.pt': 'Portuguese (Brazil)',
      'hero.eyebrow': 'Native WhatsApp for the desktop',
      'hero.title': 'WhatsApp, native and fast.',
      'hero.lead': 'A real desktop client for your conversations and media. Rust and egui at the core, an encrypted archive on your computer, and no browser engine in between.',
      'hero.download': 'Download for desktop',
      'hero.github': 'View on GitHub',
      'hero.platform': 'Linux, macOS and Windows \u00b7 MIT licensed',
      'hero.videoLabel': 'A short tour of ZapWell 0.24: chats, media, replies, themes and scheduled messages',
      'hero.play': 'Watch the film',
      'hero.playAria': 'Play the ZapWell 0.24 film',
      'hero.videoFallback': 'Your browser cannot play this video.',
      'hero.videoFallbackLink': 'Open the film',
      'stats.openValue': 'under 1 s',
      'stats.openLabel': 'to open',
      'stats.ramValue': '~200 MB',
      'stats.ramLabel': 'of RAM',
      'stats.engineValue': 'no',
      'stats.engineLabel': 'browser engine',
      'stats.licenseValue': 'MIT',
      'stats.licenseLabel': 'licensed',
      'features.kicker': 'Features',
      'features.title': 'Everything you use, without the browser.',
      'features.lead': 'Chat, share, schedule and stay reachable. Every part is built into the app, not wrapped around a web page.',
      'feature.native.title': 'Native to the core',
      'feature.native.body': 'Rust, egui and fastframe draw the interface directly. There is no Chromium, Electron or embedded web page.',
      'feature.voice.title': 'Voice, in the chat',
      'feature.voice.body': 'Record OGG/Opus voice messages in the composer and play incoming ones without leaving the conversation.',
      'feature.scheduled.title': 'Send it later',
      'feature.scheduled.body': 'Write a message or stage an attachment now, and it goes out from 10 minutes to 14 days later. The queue stays on this computer.',
      'feature.files.title': 'Every kind of attachment',
      'feature.files.body': 'Photos, files, stickers, GIFs, polls, locations and link previews arrive ready to use, with captions where they belong.',
      'feature.numbers.title': 'More than one number',
      'feature.numbers.body': 'Link several WhatsApp numbers and move between them in the same window.',
      'feature.tray.title': 'Still there when closed',
      'feature.tray.body': 'Closing the window keeps ZapWell in the tray. Notifications show the chat picture and a one-line preview.',
      'feature.themes.title': 'Light, dark or yours',
      'feature.themes.body': 'Follow the system, choose a theme, build a custom palette, or use your Omarchy desktop theme on Linux.',
      'feature.privacy.title': 'Private by default',
      'feature.privacy.body': 'The encrypted archive stays here, with its key in the OS keyring. No telemetry, no ads, no hosted backend.',
      'screens.kicker': 'Screens',
      'screens.title': 'Your chats, at home on the desktop.',
      'screens.lead': 'A real window for conversations, media and the messages waiting to go out.',
      'screen.dark.caption': 'Chats, media and scheduled messages in one window',
      'screen.dark.alt': "ZapWell's dark chat window with a conversation, a photo, a voice message and the scheduled messages queue",
      'screen.light.caption': "Light, dark, or the system's appearance",
      'screen.light.alt': 'ZapWell in the light theme, with a conversation open beside the chat list',
      'screen.interactive.caption': 'Buttons, media and rich messages, rendered natively',
      'screen.interactive.alt': 'ZapWell showing an interactive message with buttons and a photo in a conversation',
      'privacy.kicker': 'Privacy',
      'privacy.title': 'Your messages are not our business.',
      'privacy.p1': 'ZapWell talks to WhatsApp as a device linked to your account, not through a server of ours. There is no ZapWell account to create and no hosted backend to trust.',
      'privacy.p2': "Your chats are stored on this computer in an encrypted SQLCipher archive, with its key in the operating system's keyring. Locked chats and an optional app lock keep the window private when you step away.",
      'privacy.cardTitle': 'What stays here',
      'privacy.point1Title': 'No telemetry',
      'privacy.point1Body': 'Nothing about how you use ZapWell is collected or sent to us.',
      'privacy.point2Title': 'No ZapWell account',
      'privacy.point2Body': 'Link your phone directly. There is no separate sign-up and no hosted backend.',
      'privacy.point3Title': 'Encrypted archive',
      'privacy.point3Body': "Chats are stored locally with SQLCipher, and the key stays in your operating system's keyring.",
      'privacy.point4Title': 'MIT licensed',
      'privacy.point4Body': 'The client is MIT licensed, with one Rust codebase for every platform.',
      'privacy.source': 'See the project on GitHub',
      'privacy.sourceAria': 'See the ZapWell project on GitHub',
      'download.kicker': 'Download',
      'download.title': 'Take WhatsApp out of the browser.',
      'download.lead': 'Free and MIT licensed, with a package for each desktop. Open the repository on GitHub.',
      'download.detected': 'Detected',
      'download.linux.formats': 'DEB, RPM, AppImage, Flatpak and tarball.',
      'download.linux.detail': 'Pick the package that fits your distribution.',
      'download.linux.action': 'Download for Linux',
      'download.macos.formats': 'Universal DMG, signed and notarized.',
      'download.macos.detail': 'One build for Apple silicon and Intel.',
      'download.macos.action': 'Download for macOS',
      'download.windows.formats': 'MSI and zip for x86_64 and ARM64.',
      'download.windows.detail': 'Native builds for both architectures.',
      'download.windows.action': 'Download for Windows',
      'download.note': 'The repository is private, so downloads need a GitHub account with access. Open the repository and use the Releases tab. Each release includes checksums.txt for verification.',
      'footer.tagline': 'WhatsApp, native and fast.',
      'footer.product': 'Product',
      'footer.releases': 'Repository',
      'footer.project': 'Project',
      'footer.source': 'Source',
      'footer.license': 'License',
      'footer.docs': 'Documentation',
      'footer.madeBy': 'Made by',
      'footer.disclaimer': 'ZapWell is an independent project, not affiliated with or endorsed by WhatsApp LLC or Meta. WhatsApp is a trademark of WhatsApp LLC.',
      'notfound.kicker': '404',
      'notfound.title': 'This chat does not exist.',
      'notfound.body': 'The page you are looking for moved, or was never here. Head back to the landing page.',
      'notfound.action': 'Back to ZapWell'
    },
    'pt-BR': {
      'meta.title': 'ZapWell: WhatsApp nativo e rápido.',
      'meta.description': 'Um cliente WhatsApp nativo para Linux, macOS e Windows, feito em Rust. Arquivo local criptografado, sem navegador embutido e sem telemetria. Licença MIT.',
      'meta.title404': 'Página não encontrada | ZapWell',
      'meta.description404': 'A página que você procurava não foi encontrada em zapwell.systo.com.br.',
      'skip': 'Ir para o conteúdo',
      'brand.home': 'Início do ZapWell',
      'nav.label': 'Principal',
      'nav.features': 'Recursos',
      'nav.screens': 'Telas',
      'nav.privacy': 'Privacidade',
      'nav.download': 'Baixar',
      'nav.github': 'GitHub',
      'nav.githubAria': 'ZapWell no GitHub',
      'lang.label': 'Idioma',
      'lang.en': 'Inglês',
      'lang.pt': 'Português (Brasil)',
      'hero.eyebrow': 'WhatsApp nativo para o desktop',
      'hero.title': 'WhatsApp, nativo e rápido.',
      'hero.lead': 'Um cliente de desktop de verdade para suas conversas e mídia. Rust e egui no centro, um arquivo criptografado no seu computador e nenhum navegador no meio.',
      'hero.download': 'Baixar para desktop',
      'hero.github': 'Ver no GitHub',
      'hero.platform': 'Linux, macOS e Windows \u00b7 licença MIT',
      'hero.videoLabel': 'Um tour curto pelo ZapWell 0.24: conversas, mídia, respostas, temas e mensagens agendadas',
      'hero.play': 'Ver o filme',
      'hero.playAria': 'Reproduzir o filme do ZapWell 0.24',
      'hero.videoFallback': 'Seu navegador não consegue reproduzir este vídeo.',
      'hero.videoFallbackLink': 'Abrir o filme',
      'stats.openValue': 'menos de 1 s',
      'stats.openLabel': 'para abrir',
      'stats.ramValue': '~200 MB',
      'stats.ramLabel': 'de RAM',
      'stats.engineValue': 'nenhum',
      'stats.engineLabel': 'navegador embutido',
      'stats.licenseValue': 'MIT',
      'stats.licenseLabel': 'licença',
      'features.kicker': 'Recursos',
      'features.title': 'Tudo o que você usa, sem o navegador.',
      'features.lead': 'Converse, compartilhe, agende e continue por perto. Cada parte está no app, não em uma página web embrulhada.',
      'feature.native.title': 'Nativo de verdade',
      'feature.native.body': 'Rust, egui e fastframe desenham a interface diretamente. Não há Chromium, Electron nem página web embutida.',
      'feature.voice.title': 'Voz na conversa',
      'feature.voice.body': 'Grave mensagens de voz OGG/Opus no compositor e ouça as recebidas sem sair da conversa.',
      'feature.scheduled.title': 'Envie depois',
      'feature.scheduled.body': 'Escreva uma mensagem ou prepare um anexo agora, e ele sai de 10 minutos a 14 dias depois. A fila fica neste computador.',
      'feature.files.title': 'Todo tipo de anexo',
      'feature.files.body': 'Fotos, arquivos, figurinhas, GIFs, enquetes, localizações e prévias de link chegam prontos para usar, com legendas onde elas pertencem.',
      'feature.numbers.title': 'Mais de um número',
      'feature.numbers.body': 'Vincule vários números do WhatsApp e alterne entre eles na mesma janela.',
      'feature.tray.title': 'Continua quando fecha',
      'feature.tray.body': 'Fechar a janela mantém o ZapWell na bandeja. As notificações mostram a foto da conversa e uma prévia de uma linha.',
      'feature.themes.title': 'Claro, escuro ou seu',
      'feature.themes.body': 'Siga o sistema, escolha um tema, crie uma paleta própria ou use o tema do Omarchy no Linux.',
      'feature.privacy.title': 'Privado por padrão',
      'feature.privacy.body': 'O arquivo criptografado fica aqui, com a chave no chaveiro do sistema. Sem telemetria, sem anúncios, sem servidor nosso.',
      'screens.kicker': 'Telas',
      'screens.title': 'Suas conversas em casa no desktop.',
      'screens.lead': 'Uma janela de verdade para conversas, mídia e as mensagens esperando para sair.',
      'screen.dark.caption': 'Conversas, mídia e mensagens agendadas em uma janela',
      'screen.dark.alt': 'A janela escura do ZapWell com uma conversa, uma foto, uma mensagem de voz e a fila de mensagens agendadas',
      'screen.light.caption': 'Claro, escuro ou a aparência do sistema',
      'screen.light.alt': 'O ZapWell com o tema claro e uma conversa aberta ao lado da lista de conversas',
      'screen.interactive.caption': 'Botões, mídia e mensagens ricas, renderizados nativamente',
      'screen.interactive.alt': 'O ZapWell mostrando uma mensagem interativa com botões e uma foto em uma conversa',
      'privacy.kicker': 'Privacidade',
      'privacy.title': 'Suas mensagens não são o nosso negócio.',
      'privacy.p1': 'O ZapWell fala com o WhatsApp como um dispositivo vinculado à sua conta, não por um servidor nosso. Não existe conta ZapWell para criar nem backend hospedado em que confiar.',
      'privacy.p2': 'As conversas ficam neste computador, em um arquivo criptografado com SQLCipher e uma chave guardada no chaveiro do sistema operacional. Conversas bloqueadas e uma trava opcional do app protegem a janela quando você se afasta.',
      'privacy.cardTitle': 'O que fica aqui',
      'privacy.point1Title': 'Sem telemetria',
      'privacy.point1Body': 'Nada sobre como você usa o ZapWell é coletado ou enviado para nós.',
      'privacy.point2Title': 'Sem conta ZapWell',
      'privacy.point2Body': 'Vincule seu telefone direto. Não há cadastro separado nem backend hospedado.',
      'privacy.point3Title': 'Arquivo criptografado',
      'privacy.point3Body': 'As conversas ficam locais com SQLCipher, e a chave fica no chaveiro do sistema.',
      'privacy.point4Title': 'Licença MIT',
      'privacy.point4Body': 'O cliente tem licença MIT, com um único código em Rust para todas as plataformas.',
      'privacy.source': 'Ver o projeto no GitHub',
      'privacy.sourceAria': 'Ver o projeto do ZapWell no GitHub',
      'download.kicker': 'Baixar',
      'download.title': 'Tire o WhatsApp do navegador.',
      'download.lead': 'Gratuito e com licença MIT, com um pacote para cada desktop. Abra o repositório no GitHub.',
      'download.detected': 'Detectado',
      'download.linux.formats': 'DEB, RPM, AppImage, Flatpak e tarball.',
      'download.linux.detail': 'Escolha o pacote que combina com a sua distribuição.',
      'download.linux.action': 'Baixar para Linux',
      'download.macos.formats': 'DMG universal, assinado e notarizado.',
      'download.macos.detail': 'Uma compilação para Apple silicon e Intel.',
      'download.macos.action': 'Baixar para macOS',
      'download.windows.formats': 'MSI e zip para x86_64 e ARM64.',
      'download.windows.detail': 'Compilações nativas para as duas arquiteturas.',
      'download.windows.action': 'Baixar para Windows',
      'download.note': 'O repositório é privado, então o download exige uma conta GitHub com acesso. Abra o repositório e use a aba Releases. Cada versão inclui checksums.txt para verificação.',
      'footer.tagline': 'WhatsApp, nativo e rápido.',
      'footer.product': 'Produto',
      'footer.releases': 'Repositório',
      'footer.project': 'Projeto',
      'footer.source': 'Código',
      'footer.license': 'Licença',
      'footer.docs': 'Documentação',
      'footer.madeBy': 'Feito por',
      'footer.disclaimer': 'O ZapWell é um projeto independente, sem afiliação ou endosso do WhatsApp LLC ou da Meta. WhatsApp é uma marca registrada do WhatsApp LLC.',
      'notfound.kicker': '404',
      'notfound.title': 'Esta conversa não existe.',
      'notfound.body': 'A página que você procura mudou de lugar, ou nunca esteve aqui. Volte para a página inicial.',
      'notfound.action': 'Voltar ao ZapWell'
    }
  };

  var defaultLanguage = 'pt-BR';
  var storageKey = 'zapwell-language';
  var currentLanguage = defaultLanguage;
  var metaDescription = document.querySelector('meta[name="description"]');
  var languageButtons = document.querySelectorAll('[data-lang]');

  function normalizeLanguage(value) {
    if (value === 'en' || value === 'en-US') return 'en';
    if (value === 'pt' || value === 'pt-BR') return 'pt-BR';
    return defaultLanguage;
  }

  function readStoredLanguage() {
    try {
      return window.localStorage.getItem(storageKey);
    } catch (error) {
      return null;
    }
  }

  function storeLanguage(language) {
    try {
      window.localStorage.setItem(storageKey, language);
    } catch (error) {
      /* Private mode or a blocked storage API: language still changes for this page. */
    }
  }

  function applyLanguage(language) {
    currentLanguage = normalizeLanguage(language);
    var dictionary = messages[currentLanguage];
    var fallback = messages[defaultLanguage];

    document.documentElement.lang = currentLanguage;

    document.querySelectorAll('[data-i18n]').forEach(function (element) {
      var key = element.getAttribute('data-i18n');
      var value = dictionary[key] !== undefined ? dictionary[key] : fallback[key];
      if (typeof value === 'string') element.textContent = value;
    });

    document.querySelectorAll('[data-i18n-aria]').forEach(function (element) {
      var key = element.getAttribute('data-i18n-aria');
      var value = dictionary[key] !== undefined ? dictionary[key] : fallback[key];
      if (typeof value === 'string') element.setAttribute('aria-label', value);
    });

    document.querySelectorAll('[data-i18n-alt]').forEach(function (element) {
      var key = element.getAttribute('data-i18n-alt');
      var value = dictionary[key] !== undefined ? dictionary[key] : fallback[key];
      if (typeof value === 'string') element.setAttribute('alt', value);
    });

    var titleKey = (document.body && document.body.getAttribute('data-title-key')) || 'meta.title';
    var descriptionKey = (document.body && document.body.getAttribute('data-description-key')) || 'meta.description';
    var title = dictionary[titleKey] !== undefined ? dictionary[titleKey] : fallback[titleKey];
    var description = dictionary[descriptionKey] !== undefined ? dictionary[descriptionKey] : fallback[descriptionKey];

    if (title) document.title = title;
    if (metaDescription && description) metaDescription.setAttribute('content', description);

    languageButtons.forEach(function (button) {
      var pressed = button.getAttribute('data-lang') === currentLanguage;
      button.setAttribute('aria-pressed', pressed ? 'true' : 'false');
    });
  }

  languageButtons.forEach(function (button) {
    button.addEventListener('click', function () {
      var language = normalizeLanguage(button.getAttribute('data-lang'));
      applyLanguage(language);
      storeLanguage(language);
    });
  });

  window.addEventListener('storage', function (event) {
    if (event.key === storageKey) applyLanguage(normalizeLanguage(event.newValue));
  });

  applyLanguage(normalizeLanguage(readStoredLanguage()));

  /* Mark the visitor's desktop platform without changing the layout. */
  function detectPlatform() {
    var userAgent = navigator.userAgent || '';
    if (/Android|iPhone|iPad|iPod|Mobile|CrOS/i.test(userAgent)) return null;

    var platform = (navigator.userAgentData && navigator.userAgentData.platform) || navigator.platform || '';
    if (/win/i.test(platform) || /Windows/i.test(userAgent)) return 'windows';
    if (/mac/i.test(platform) || /Macintosh|Mac OS X/i.test(userAgent)) return 'macos';
    if (/linux/i.test(platform) || /Linux|X11/i.test(userAgent)) return 'linux';
    return null;
  }

  var detectedPlatform = detectPlatform();
  if (detectedPlatform) {
    var matchingCard = document.querySelector('[data-platform="' + detectedPlatform + '"]');
    if (matchingCard) matchingCard.classList.add('is-detected');
  }

  /* Header depth once the page moves. */
  var header = document.querySelector('[data-site-header]');
  if (header) {
    var updateHeader = function () {
      header.classList.toggle('is-scrolled', window.scrollY > 6);
    };
    updateHeader();
    window.addEventListener('scroll', updateHeader, { passive: true });
  }

  /* Load the hero film only after the person asks for it. */
  var video = document.querySelector('.hero-video');
  var videoPlay = document.querySelector('[data-video-play]');

  if (video && videoPlay) {
    videoPlay.addEventListener('click', function () {
      video.controls = true;
      videoPlay.hidden = true;
      var request = video.play();
      if (request && typeof request.catch === 'function') {
        request.catch(function () {
          video.controls = false;
          videoPlay.hidden = false;
        });
      }
      video.focus();
    });
  }

})();
