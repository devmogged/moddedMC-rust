//! Native dialog presentation of the released Network Guide.
//! Original text pages and recipe identifiers keep their released order.
//! Patchouli's graphical layout, inline interactions and recipe widgets are not emulated here.

use moddedmc_api::{
    Player,
    guide::{Book, Entry, Visibility, locale_key},
    interaction::{UseItem, UseResult},
};

pub(super) const ITEM: &str = "storagenetwork:network_book";
const GUIDE_ID: &str = "storagenetwork:network_guide";
const LOCALES: [&str; 8] = ["en_us", "de_de", "hu_hu", "it_it", "ja_jp", "pt_br", "ru_ru", "uk_ua"];
const ENTRY_COUNT: usize = 39;

// Empty strings represent absent release keys, not invented translations.
// Each original page and title falls back to English independently.
struct Localized([&'static str; LOCALES.len()]);

impl Localized {
    const fn get(&self, locale: usize) -> &'static str {
        if self.0[locale].is_empty() { self.0[0] } else { self.0[locale] }
    }
}

struct ReleasedEntry {
    path: &'static str,
    parent: &'static str,
    links: &'static [&'static str],
    title: Localized,
    pages: &'static [Localized],
    recipe: Option<&'static str>,
}

// Exact original translation values from the SSN 26.1.2-1.13.2 guide keys.
// The current native chapter navigation retains its already released entry order.
#[rustfmt::skip]
const RELEASED: [ReleasedEntry; ENTRY_COUNT] = [
    ReleasedEntry {
        path: "root", parent: "", links: &["getstarted", "blocks", "cables", "remotes", "upgrades"],
        title: Localized(["Network Guide Book", "", "", "Libro guida della rete", "ネットワーク手引書", "Livro Guia da Rede", "Сетевой справочник", "Керівництво по мережам"]),
        pages: &[
            Localized(["Simple storage network will manage all your inventories.  See $(l:gs_setup)Getting started$(/l) or look up an item ", "", "", "La rete di archiviazione semplice gestirà tutti i tuoi inventari.  Vedere $(l:gs_setup) Introduzione$(/l) o cerca un oggetto ", "シンプル収納ネットワークはあなたの全ての収納物を管理します。$(l:gs_setup)はじめに$(/l)を参照するか、アイテムを見つけてください。", "Uma rede de armazenamento simples irá gerenciar todos os seus estoques. Veja $(l:gs_setup)Introdução$(/l) ou procure um item ", "Simple Storage Network будет управлять всеми Вашими запасами. Читайте $(l:gs_setup)Первые шаги$(/l) или найдите нужный предмет!", "Проста мережа сховищ керуватиме всіма вашими запасами. Дивіться $(l:gs_setup)Початок роботи$(/l). "]),
        ],
        recipe: None,
    },
    ReleasedEntry {
        path: "getstarted", parent: "root", links: &["gs_setup", "gs_chunks", "gs_priority"],
        title: Localized(["Getting Started", "", "", "Introduzione", "はじめに", "Introdução", "Введение", "Почнімо"]),
        pages: &[
            Localized(["Various guide pages", "", "", "Varie pagine di guida", "その他の解説ページ", "Várias páginas de guia", "Различные страницы руководства", "Різні сторінки керівництва"]),
        ],
        recipe: None,
    },
    ReleasedEntry {
        path: "blocks", parent: "root", links: &["master", "request", "request_expanded", "inventory", "collector", "drawer", "exchange", "cradle", "receiver"],
        title: Localized(["Blocks", "", "", "Blocchi", "ブロック", "Blocos", "Блоки", "Блоки"]),
        pages: &[
            Localized(["All the network blocks connect normally to any network cable or block, and provide different access or functions of the network.  ", "", "", "Tutti i blocchi di rete si collegano normalmente a qualsiasi cavo o blocco di rete, e forniscono diversi accessi o funzioni della rete.  ", "全てのネットワーク系ブロックは、どんなネットワーク系ブロックやケーブルに接続可能であり、異なるアクセス方法やネットワークの機能を提供します。", "Todos os blocos de rede se conectam normalmente a qualquer cabo ou bloco de rede e fornecem acesso ou funções diferentes da rede.  ", "Все сетевые блоки нормально подключаются к любому сетевому кабелю или блоку и обеспечивают доступ или различные функции сети.", "Всі мережеві блоки нормально підключаються до будь-якого мережевого кабелю або блоку і забезпечують різний доступ або функції мережі.  "]),
        ],
        recipe: None,
    },
    ReleasedEntry {
        path: "cables", parent: "root", links: &["kabel", "storage_kabel", "filter_kabel", "import_kabel", "import_filter_kabel", "export_kabel", "process_kabel"],
        title: Localized(["Cables", "", "", "Cavi", "ケーブル", "Cabos", "Кабели", "Кабелі"]),
        pages: &[
            Localized(["Cables join blocks and nodes to the network.  A valid network needs at exactly one $(l:master)Root$(/l) node.  Then you will need at least one inventory with a $(l:storage_kabel)Link$(/l) cable", "", "", "I cavi uniscono blocchi e nodi alla rete.  Una rete valida ha bisogno esattamente di un nodo $(l:master)Radice$(/l).  Quindi è necessario almeno un inventario con un cavo di $(l:storage_kabel)collegamento$(/l)", "ケーブルで接続することで、ブロックやノードをネットワークに参加させます。有効なネットワークには、$(l:master)マネージャt$(/l)を1つだけ設置し、最低でもひとつのコンテナを$(l:storage_kabel)リンク$(/l)ケーブルで接続する必要があります。", "Os cabos unem blocos e nós à rede. Uma rede válida precisa de exatamente um nó  $(l:master)raiz$(/l). Então você vai precisar de pelo menos um inventário com um cabo de $(l:storage_kabel)link$(/l)", "Кабели соединяют блоки и узлы в сеть. Действующая сеть должна иметь ровно один $(l:master)контроллер$(/l). Также понадобится как минимум 1 $(l:storage_kabel)кабель связи$(/l), подключённый к инвентарю.", "Кабелі з'єднують блоки та вузли у мережу. Дійсна мережа повинна мати рівно один $(l:master)корінь$(/l). Тоді вам знадобиться принаймні один інвентар зі $(l:storage_kabel)з'єднувальним кабелем$(/l)"]),
        ],
        recipe: None,
    },
    ReleasedEntry {
        path: "remotes", parent: "root", links: &["inventory_remote", "crafting_remote", "expanded_remote", "collector_remote", "picker_remote", "builder_remote"],
        title: Localized(["Remotes", "", "", "Telecomandi", "遠隔操作", "Dispositivo Remoto", "Портативность", "Пульти"]),
        pages: &[
            Localized(["Use your new remote on the $(l:master)Root$(/l) to set up its network binding.  Each Remote is bound to a root nodes exact (x,y,z,d) position, and can access the network inventory as long as the root not is unbroken and in a loaded chunk.  They are wireless with an unbound range.  ", "", "", "Usa il tuo nuovo telecomando sulla $(l:master)Radice$(/l) per impostare il suo binding di rete.  Ogni telecomando è legato alla posizione esatta (x,y,z,d) di un nodo radice, e può accedere all'inventario di rete finché la radice è intatta e in un chunk caricato.  Sono senza fili con un raggio d'azione non vincolato.  ", "リモコンをネットワークに接続するため、リモコンを$(l:master)マネージャ$(/l)に対して使用してください。各リモコンはマネージャと座標・ディメンジョンによって関連付けられており、マネージャが壊されなければチャンクに読み込まれている間アクセス可能です。距離による制限はありません。", "Use seu novo dispositivo remoto na $(l:master)Raiz$(/l) para configurar sua ligação de rede. Cada dispositivo remoto está ligado à posição (x,y,z,d) exata de um nó raiz e pode acessar o inventário da rede, desde que a raiz não esteja intacta e em um pedaço carregado. Eles são sem fio com um alcance ilimitado  ", "Используйте на $(l:master)контроллере$(/l) для настройки связи. Каждое устройство привязано к точной позиции (x,y,z,d) контроллера, и может получить доступ к инвентарю до тех пор, пока контроллер не разрушен и находится в загруженном чанке. Радиус действия не ограничен!", "Використовуйте ваш новий пульт на $(l:master)корені$(/l), щоб налаштувати його прив'язку до мережі. Кожен пульт прив'язано до кореня мережі з точним (x,y,z,d) розташуванням, і він може отримати доступ до мережевого інвентарю, доки кореневий вузол не зломано і не завантажено.  Вони бездротові з необмеженим радіусом дії.  "]),
        ],
        recipe: None,
    },
    ReleasedEntry {
        path: "upgrades", parent: "root", links: &["speed_upgrade", "slow_upgrade", "stack_upgrade", "single_upgrade", "stock_upgrade", "operation_upgrade", "void_upgrade", "chunkload_upgrade"],
        title: Localized(["Upgrades", "", "", "Potenziamenti", "強化ユニット", "Atualizações", "Улучшения", "Покращення"]),
        pages: &[
            Localized(["Upgrades are used in slots of the $(l:export_kabel)Export Cable$(/l) and $(l:import_filter_kabel)Filtered Import cable$(/l)", "", "", "Gli aggiornamenti vengono utilizzati nelle slot del $(l:export_kabel) cavo di esportazione$ (/l) e $(l:import_filter_kabel) Cavo di importazione filtrato (/l)", "強化ユニットは$(l:export_kabel)出力ケーブル$(/l)や$(l:import_filter_kabel)フィルタリングされた入力ケーブル$(/l)のスロットにセットして使用します。", "As atualizações são usadas em slots do $(l:export_kabel)Cabo de Exportação$(/l) e no $(l:import_filter_kabel)Cabo de Importação com Filtro$(/l)", "Улучшения используются в слотах $(l:export_kabel)кабеля экспорта$(/l) и $(l:import_filter_kabel)фильтрующего кабеля импорта$(/l)", "Покращення використовуються у слотах $(l:export_kabel)експортного кабелю$(/l) та $(l:import_filter_kabel)Фільтрованого імпортного кабелю$(/l)"]),
        ],
        recipe: None,
    },
    ReleasedEntry {
        path: "gs_setup", parent: "getstarted", links: &[],
        title: Localized(["Network Setup", "", "", "Impostazione della rete", "ネットワーク設定", "Configuração da Rede", "Первые шаги", "Налаштування мережі"]),
        pages: &[
            Localized(["A short guide to getting started with Simple Storage Network. Once you gather some ingredients, some $(l:kabel)Link Cables$(/l) and a $(l:master)Network Root$(/l).  Your Network is running once these are placed in your world.  The $(l:storage_kabel)Link Cables$(/l) will connect a chest or other inventory to your network.  For access, look into $(l:inventory_remote)Remotes$(/l) or $(l:request)Tables$(/l). ", "", "", "Una breve guida per iniziare con la Rete di archiviazione semplice. Una volta raccolti alcuni ingredienti, alcuni $(l:kabel)Cavi di collegamento$(/l) e un $(l:master)Radice della rete$(/l).  La vostra rete è in funzione una volta che questi sono posizionati nel vostro mondo.  I $(l:storage_kabel)Cavi di collegamento$(/l) collegheranno un baule o un altro inventario alla vostra rete.  Per l'accesso, guarda i $(l:inventory_remote)Telecomandi$(/l) o i $(l:request)Banchi$(/l). ", "Simple Storage Networkを使い始めるための短い手引書。まず素材と$(l:kabel)リンクケーブル$(/l)、$(l:master)ネットワークマネージャ$(/l)を準備してください。ワールドにそれらを設置すればネットワークは機能します。$(l:storage_kabel)リンクケーブル$(/l)はチェストや他のコンテナをネットワークに接続します。アクセスするためには、$(l:inventory_remote)リモコン$(/l)や$(l:request)ブロック$(/l)が必要です。", "Um breve guia de introdução ao Simple Storage Network. Depois de reunir alguns ingredientes, alguns $(l:kabel)Cabos de Link$(/l) e uma $(l:master)Raiz de Rede$(/l). Sua rede estará funcionando assim que eles forem colocados em seu mundo. Os $(l:storage_kabel)Cabos de Link$(/l) conectarão um baú ou outro inventário à sua rede. Para obter acesso, procure em $(l:inventory_remote)Dispositivos Remotos$(/l) ou $(l:request)Tabelas$(/l). ", "Краткое руководство по началу работы с Simple Storage Network. Как только вы соберёте некоторые ингредиенты, несколько $(l:kabel)кабелей связи$(/l) и $(l:master)контроллер сети$(/l). Ваша сеть будет запущена, как только они будут размещены в мире. $(l:storage_kabel)Кабели связи$(/l) подключают сундук или другой инвентарь к сети. Для получения доступа, ознакомьтесь с $(l:inventory_remote)беспроводными$(/l) или $(l:request)обычными терминалами$(/l).", "Короткий посібник з початку роботи з Simple Storage. Після того, як ви зберете деякі інгредієнти, кілька $(l:kabel)мережевих кабелів$(/l) і $(l:master)корінь$(/l). Ваша мережа буде запущена, як тільки ці компоненти буде розміщено у вашому світі.  $(l:storage_kabel)Мережевий кабель$(/l) з'єднає скриню або інший інвентар з вашою мережею. Щоб отримати доступ, перегляньте $(l:inventory_remote)пульти$(/l) або $(l:request)столи$(/l). "]),
            Localized(["Try using bookmarks feature", "", "", "Prova ad usare la funzione segnalibri", "ブックマーク機能を使用する", "Tente usar o recurso de favoritos", "Попробуйте использовать функцию закладок!", "Спробуйте скористатися функцією закладок"]),
        ],
        recipe: None,
    },
    ReleasedEntry {
        path: "gs_chunks", parent: "getstarted", links: &[],
        title: Localized(["Chunks", "", "", "Chunk", "チャンク", "Chunks", "Чанки", "Чанки"]),
        pages: &[
            Localized(["Any network is only running in the world if its $(l:master)Root Node$(/l) is in a loaded chunk of the world.  Endpoint cables in the network such as $(l:storage_kabel)Link cables$(/l) may be in a different chunk than the network root, and may be individually disconnected depending on their own chunk.  You can have multiple networks per chunk, world, or dimension.   ", "", "", "Qualsiasi rete è in funzione nel mondo solo se il suo $(l:master)Nodo radice$(/l) è in un chunk caricato del mondo.  I cavi di estremità nella rete come i $(l:storage_kabel)cavi di collegamento$(/l) possono essere in un chunk diverso dalla radice della rete, e possono essere disconnessi individualmente a seconda del loro chunk.  Puoi avere più reti per chunk, mondo o dimensione.   ", "どんなネットワークも、$(l:master)ネットワークマネージャ$(/l)がワールドで読み込まれているチャンクにある場合のみ稼働します。$(l:storage_kabel)リンクケーブル$(/l)のようなケーブルの終点は、ネットワークマネージャと異なるチャンクに配置する場合、それぞれの設置されたチャンクによって切断される可能性があります。チャンク、ワールド、ディメンジョンに応じて複数のネットワークを作ることも可能です。", "Qualquer rede só está funcionando no mundo se seu nó $(l:master)Raiz(/l) estiver em um pedaço carregado do mundo. Cabos de Ponto de Extremidade na rede, como $(l:storage_kabel)Cabos de Link(/l), podem estar em um pedaço diferente da raiz da rede e podem ser desconectados individualmente, dependendo de seu próprio chunk. Você pode ter várias redes por chunk, mundo ou dimensão.   ", "Любая сеть работает в мире, только если её $(l:master)контроллер$(/l) находится в загруженном чанке. Конечные кабели в сети, такие как $(l:storage_kabel)кабели связи$(/l) могут находиться в другом чанке, нежели контроллер, и могут быть индивидуально отключены в зависимости от их собственного чанка. Вы можете иметь несколько сетей в одном чанке, мире или измерении.", "Будь-яка мережа працює у світі, лише якщо її $(l:master)корінь$(/l) знаходиться у завантаженому чанку. Кінцеві кабелі мережі, такі як $(l:storage_kabel)мережевий кабель$(/l), можуть перебувати у іншому чанку, ніж короень мережі, і можуть бути окремо від'єднані залежно від їхнього чанку.  Ви можете мати декілька мереж на один чанк, світ або вимір.   "]),
            Localized(["$(li)Spread Example: so its possible for a network to have 20 link cables but 5 are in an unloaded chunk.  Network screens/remotes will still open since the root is loaded, any contents from those unloaded cables are not seen. $(li)Remote example: I build my storage network far away from $(t:which are always loaded)spawn chunks$(/t), in a distant ocean base.  When I go to the nether, the overworld chunks with the Root block are unloaded, so my $(l:inventory_remote)Remotes$(/l) cannot connect", "", "", "$(li)Esempio di diffusione: quindi è possibile che una rete abbia 20 cavi di collegamento ma 5 sono in un chunk non caricato. Gli schermi/telecomandi di rete si apriranno ancora poiché la radice è caricata, qualsiasi contenuto di quei cavi non viene visualizzato. $(li)Esempio remoto: costruisco la mia rete di archiviazione lontano dai $(t: che sono sempre caricati)chunk di generazione$(/t), in una base oceanica lontana. Quando vado nel nether, i chunk nell'overworld con il blocco Radice vengono scaricati, quindi il mio $(l:inventory_remote)Telecomando$(/l) non può connettersi", "$(li)応用例: したがって、20本のリンクケーブルがあるネットワークであっても、5本はチャンクの読み込み範囲外にある可能性があります。接触・遠隔問わず、ネットワークマネージャが読み込まれていれば画面を開けますが、読み込まれていないケーブルの接続先にあるコンテナ内のアイテムは見えません。$(li)遠隔操作の例:$(t:スポーンチャンクは常に読み込まれます)スポーンチャンク$(/t)から遠く離れた、海上拠点上にネットワークを構築したとします。ネザーに行くとマネージャのあるチャンクが読み込まれなくなるため、$(l:inventory_remote)遠隔操作$(/l)で接続できなくなります。", "$(li)Exemplo de propagação: então é possível que uma rede tenha 20 cabos de link, mas 5 estão em um pedaço não carregado. Telas / dispositivos remotos de rede ainda serão abertos desde que a raiz seja carregada, qualquer conteúdo desses cabos descarregados não será visto. $(li)Exemplo dispositivos remotos: eu construo minha rede de armazenamento longe de $(t:que estão sempre carregados)chunks de spawn$(/t), em uma base oceânica distante. Quando eu vou para o nether, os chunks de overworld com o bloco Raiz são descarregados, então meus $(l:inventory_remote)dispositivos remotos(/l) não podem se conectar", "$(li)Пример распространения: в сети может быть 20 кабелей связи, но 5 из них находятся в незагруженном чанке. $(li)Дистанционный пример: Я строю свою сеть хранения далеко от $(t:which are always loaded)спаун чанков$(/t), на далёкой океанской базе. Когда я отправляюсь в нижний мир, чанк с контроллером выгружается и я не могу использовать свой $(l:inventory_remote)беспроводной терминал$(/l), так как он не может подключится к системе.", "$(li)Приклад розподілу: У мережі може бути 20 з'єднувальних кабелів, але 5 з них перебувають у нерозвантаженому блоці. Мережеві екрани/пульти все одно відкриватимуться, оскільки завантажено кореневий блок, а вміст цих вивантажених кабелів не буде видно.$(li)Віддалений приклад: Я будую свою мережу зберігання далеко від $(t:Які завжи провантажені)спавн чанків$(/t), на віддаленій океанській базі. Коли я йду в Незер, чанки в звичайному світі з блоком кореня вивантажуються, тому мої $(l:inventory_remote)пульти$(/l) не можуть під'єднатися."]),
        ],
        recipe: None,
    },
    ReleasedEntry {
        path: "gs_priority", parent: "getstarted", links: &[],
        title: Localized(["Priority", "", "", "Priorità", "優先度", "Prioridade", "Приоритеты", "Пріоритет"]),
        pages: &[
            Localized(["Cables are sorted by priority.  If no GUI is provided, for example with $(l:storge_kabel)Link Cables$(/l), the value for that cable is zero.  When user is doing an insert/extract request to the network, it will keep attempting to use smallest-prioritynodes until the request is complete.  For import/export automation, all cables are processed and priority determines the order each time, one stack-action per-tick per-cable. ", "", "", "I cavi sono ordinati per priorità.  Se non viene fornita alcuna GUI, per esempio con $(l:storge_kabel)Cavi di collegamento$(/l), il valore per quel cavo è zero.  Quando l'utente sta facendo una richiesta di inserimento/estrazione alla rete, continuerà a tentare di usare i nodi con la priorità più bassa finché la richiesta non è completa.  Per l'automazione dell'importazione/esportazione, tutti i cavi sono processati e la priorità determina l'ordine ogni volta, una stack-action per-tick per cavo. ", "ケーブルは優先度順にソートされます。$(l:storge_kabel)リンクケーブル$(/l)のように何のGUIも提供されない場合、優先度はゼロとなります。ユーザーがネットワークに対し出し入れを行っている間、処理が完了するまで最も優先度の低いノードを使用しようと試みます。入出力を自動すると、全てのケーブルは毎回優先度順に、1tick、1ケーブルごとに1スタックのアクションが処理されます。", "Os cabos são classificados por prioridade. Se nenhuma GUI for fornecida, por exemplo com $(l:storge_kabel)Cabos de Link$(/l), o valor para esse cabo é zero. Quando o usuário está fazendo uma solicitação de inserção / extração para a rede, ele continuará tentando usar nós de menor prioridade até que a solicitação seja concluída. Para automação de importação / exportação, todos os cabos são processados e a prioridade determina a ordem de cada vez, uma ação de stack por tick por cabo. ", "Кабели сортируются по приоритету. Если интерфейс у кабеля отсутствует, как например у $(l:storge_kabel)кабеля связи$(/l), значение для этого кабеля равно нулю. Когда игрок выполняет запрос на вставку или извлечение в сеть, она будет пытаться использовать узлы с наименьшим приоритетом до тех пор, пока запрос не будет завершён.", "Кабелі сортуються за пріорітетом. Якщо не передбачено інтерфейсу, наприклад, $(l:storage_kabel)мереживих кабелів$(/l), його значення дорівнює нулю. Коли користувач виконує запит на вставлення/вилучення до мережі, він намагатиметься використати вузли з найменшим пріоритетом, доки запит не буде виконано. Для автоматизації імпорту/експорту обробляються всі кабелі, а пріоритет визначає порядок кожного разу, по одній стосовій дії на тік для кожного кабелю. "]),
            Localized(["$(li)Sort cables by priority so lowest numbers are first$(li)equal numbers are together$(li)ex: [-2, -2, 0, 0, 1, 2, 4]$(li)One by one use the nodes in this order ", "", "", "$(li)Ordina i cavi per priorità in modo che i numeri più bassi siano i primi$(li)i numeri uguali sono insieme$(li)es: [-2, -2, 0, 0, 1, 2, 4]$(li)Uno per uno usa i nodi in questo ordine ", "$(li)ケーブル優先度は昇順で処理され、$(li)同一優先度は一括で処理されます。$(li)例：[-2, -2, 0, 0, 1, 2, 4]$(li)この順序で順番に処理されます。", "$(li)Classifique os cabos por prioridade para que os números$(li)mais baixos sejam os primeiros números iguais juntos$(li)Ex: [-2, -2, 0, 0, 1, 2, 4]$(li)Um por um, use os nós nesta ordem ", "Для автоматизации импорта или экспорта обрабатываются все кабели, и приоритет определяет порядок каждый раз, одно действие стека на один тик на кабель.$(br2)По очереди используются узлы в следующем порядке: отсортируйте кабели по приоритету так, чтобы:$(li)наименьшие числа были первыми;$(li)равные числа были вместе;$(li)например: [-2, -2, 0, 0, 1, 2, 4]", "$(li)Відсортуйте кабелі за пріоритетом, щоб найнижчі номери були першими$(li)Рівні числа разом$(li)приклад: [-2, -2, 0, 0, 1, 2, 4]$(li)По черзі використовуйте вузли в такому порядку. "]),
        ],
        recipe: None,
    },
    ReleasedEntry {
        path: "master", parent: "blocks", links: &[],
        title: Localized(["Storage Network Root", "Lager-Netzwerk-Master", "Hálózati tároló gyökér", "Radice della rete di archiviazione", "ネットワークマネージャ", "Raiz de Rede", "Контроллер сети хранения", "Корінь мережі"]),
        pages: &[
            Localized(["The main heart of the network. Only ONE per network, Placing more will cause one of them to break, and may cause network connection issues for remotes and cables.  Moving the root node to a new place will break the network, interrupting imports, exports, and remotes.  Multiple networks per world and dimension are fine as long as they are not connected to each other", "", "", "Il cuore principale della rete. Solo UNO per rete, metterne di più causerà la rottura di uno di essi, e può causare problemi di connessione alla rete per i telecomandi e i cavi.  Spostando il nodo principale in un nuovo posto si romperà la rete, interrompendo importazioni, esportazioni e telecomandi.  Più reti per mondo e dimensione vanno bene, purché non siano collegate tra loro.", "ネットワークの中心部です。ネットワーク1つに1つだけ必要で、2つ以上設置すると接続に問題が起きます。マネージャを別の場所に移すとネットワークが無効になり、入出力や遠隔での操作ができなくなります。相互に独立している限り、1つのワールドに複数のネットワークを作ることは可能です。", "The main heart of the network. Only ONE per network, Placing more will cause one of them to break, and may cause network connection issues for remotes and cables.  Moving the root node to a new place will break the network, interrupting imports, exports, and remotes.  Multiple networks per world and dimension are fine as long as they are not connected to each other.", "Главное сердце сети. Только ОДИН на сеть, размещение большего количества приведёт к выпадению одного из них и может вызвать проблемы с подключением к сети пультов и кабелей. Перемещение контроллера в другое место приведёт к разрыву сети, прерыванию импорта, экспорта и удалённых соединений. Несколько сетей в мире и измерении - это нормально, если они не связаны друг с другом.", "Основне ядро мережі. Лише ОДИН на мережу, розміщення більшої кількості призведе до поломки одного з них і може спричинити проблеми з підключенням до мережі пультів і кабелів.  Переміщення кореневого вузла на нове місце призведе до розриву мережі, переривання імпорту, експорту та роботи пультів.  Кілька мереж у світі та вимірі - це нормально, якщо вони не з'єднані одна з одною"]),
        ],
        recipe: Some("storagenetwork:master"),
    },
    ReleasedEntry {
        path: "request", parent: "blocks", links: &[],
        title: Localized(["Storage Request Table", "Lager-Anfrage-Tisch", "Kérvényező asztal", "Banco delle richieste di stoccaggio", "ネットワークテーブル", "Tabela de Solicitação", "Терминал крафта", "Стіл створення"]),
        pages: &[
            Localized(["Views the network inventory with full access to scroll, withdraw, and deposit items.  Custom crafting grid that pulls ingredients from the network.   See the $(l:crafting_remote)Remote version here$(/l)  ", "", "", "Visualizza l'inventario della rete con accesso completo per scorrere, ritirare e depositare oggetti.  Griglia di fabbricazione personalizzata che prende gli ingredienti dalla rete.   Vedi la versione $(l:crafting_remote)Telecomando qui$(/l)  ", "ネットワーク内のコンテナからアイテムを出し入れし、それらを素材にクラフトすることができます。$(l:crafting_remote)遠隔操作版$(/l)もあります。", "Vê o inventário da rede com acesso total para rolar, retirar e depositar itens. Grade de fabricação personalizada que extrai ingredientes da rede. Veja a  $(l:crafting_remote)versão remota aqui$(/l)  ", "Просмотр сетевого инвентаря с полным доступом к прокрутке, взятию и помещению предметов. Встроенный верстак забирает предметы из сети. Читайте про $(l:crafting_remote)беспроводную версию$(/l).", "Перегляд інвентарю мережі з повним доступом до прокрутки, вилучення та додавання предметів. Користувацька сітка створення, яка витягує інгредієнти з мережі.  Дивіться $(l:crafting_remote)віддалену версію тут$(/l)  "]),
        ],
        recipe: Some("storagenetwork:request"),
    },
    ReleasedEntry {
        path: "request_expanded", parent: "blocks", links: &[],
        title: Localized(["Expanded Request Table", "", "", "", "", "", "", ""]),
        pages: &[
            Localized(["If this is unuseable for you set your GUI SCALE to a lower number.  May only work with large scale monitor resolutions.  Views the network inventory with full access to scroll, withdraw, and deposit items.  Custom crafting grid that pulls ingredients from the network.   See the $(l:crafting_remote)Remote version here$(/l)  ", "", "", "", "", "", "", ""]),
        ],
        recipe: Some("storagenetwork:request_expanded"),
    },
    ReleasedEntry {
        path: "inventory", parent: "blocks", links: &[],
        title: Localized(["Storage Inventory", "", "Felszerelés Tároló", "Inventario di stoccaggio", "ネットワークインベントリ", "Inventário de Armazenamento", "Терминал", "Інвентар зберігання"]),
        pages: &[
            Localized(["Views the network inventory with full access to scroll, withdraw, and deposit items.  See the $(l:inventory_remote)Remote version here$(/l)  ", "", "", "Visualizza l'inventario di rete con accesso completo per scorrere, ritirare e depositare oggetti.  Vedi la versione remota $(l:inventory_remote)qui$(/l)  ", "ネットワーク内のコンテナからアイテムを出し入れできます。クラフトはできませんが、画面を広く使えます。$(l:inventory_remote)遠隔操作版$(/l)もあります。", "Views the network inventory with full access to scroll, withdraw, and deposit items.  See the $(l:inventory_remote)Remote version here$(/l)  ", "Просмотр сетевого инвентаря с полным доступом к прокрутке, взятию и помещению предметов. Читайте про $(l:inventory_remote)беспроводную версию$(/l).", "Переглядає мережевий інвентар з повним доступом до прокрутки, вилучення та додавання елементів. Дивіться $(l:inventory_remote)віддалену версію тут$(/l)  "]),
        ],
        recipe: Some("storagenetwork:inventory"),
    },
    ReleasedEntry {
        path: "collector", parent: "blocks", links: &[],
        title: Localized(["Network Collection Interface", "", "", "Interfaccia di raccolta della rete", "収集インターフェイス", "Interface de Coleta de Rede", "Сетевой интерфейс сбора", "Інтерфейс збору"]),
        pages: &[
            Localized(["This exposes the network and acts as an insert-only controller for other automation systems or storage solutions.  For example, a normal Hopper will insert items similar to the  $(l:import_kabel)Import Cable$(/l).  Does not allow any item extraction.  Try this with other storage mods!  ", "", "", "Questo espone la rete e agisce come un controllore di solo inserimento per altri sistemi di automazione o soluzioni di archiviazione.  Per esempio, una normale tramoggia posizionata puntando ad un'interfaccia di scambio in una rete, e inserirà gli oggetti in slot di rete validi come normale, simile al $(l:import_kabel)Cavo di importazione$(/l).  Non permette alcuna estrazione di oggetti.  Provalo con altre mod di archiviazione!  ", "このブロックを経由して、ネットワークを他の自動化システムや倉庫システムに公開することができ、それらからアイテムを送り込むことができます。例えば、バニラのホッパーをネットワーク上の交換インターフェイスに向けて設置すると、$(l:import_kabel)入力ケーブル$(/l)と同じようにアイテムを追加できます。アイテムを取り出すことはできません。他の倉庫Modと組み合わせてみてください！", "Isso expõe a rede e atua como um controlador somente de inserção para outros sistemas de automação ou soluções de armazenamento. Por exemplo, um Funil normal colocado apontando para uma interface de troca em uma rede e inserirá os itens em slots de rede válidos normalmente, semelhante ao $(l:import_kabel)Cabo de Importação$(/l). Não permite a extração de nenhum item. Experimente isso com outros mods de armazenamento!  ", "Это раскрывает сеть и действует как контроллер только для вставки из других систем автоматизации или систем хранения. Например, обычная воронка, поставленная на интерфейс в сети, будет помещать предметы в сеть, аналогично $(l:import_kabel)кабелю импорта$(/l). Не позволяет извлекать предметы. Попробуйте это с другими модами хранения!", "Цей блок відкриває мережу і діє як контролер лише для вставки для інших систем автоматизації або рішень для зберігання.  Наприклад, звичайна воронка, розміщена на інтерфейсі обміну, буде вставляти предмети у дійсні мережеві слоти, як зазвичай, подібно до $(l:import_kabel)імпорт кабелю$(/l).  Не дозволяє вилучати предмети.  Спробуйте це з іншими модами на сховища!  "]),
        ],
        recipe: Some("storagenetwork:collector"),
    },
    ReleasedEntry {
        path: "drawer", parent: "blocks", links: &[],
        title: Localized(["Network Drawer", "", "", "", "", "", "", ""]),
        pages: &[
            Localized(["The $(item)Network Drawer$(0) is a single-item access point bound to one item type. Place it adjacent to any cable or network block to join the network. Once it has a target item (its $(thing)imprint$(0)), the drawer shows that item floating on its front face with a live count of how many the network has.$(br2)Imprint by $(thing)right-clicking$(0) any non-1-stack item onto an empty drawer, or $(thing)shift-right-clicking$(0) any item to explicitly set/replace the imprint. $(thing)Shift-right-click with an empty hand$(0) to clear the imprint.", "", "", "", "", "", "", ""]),
            Localized(["$(bold)Inserting$(0) (right-click): $(li)$(thing)Right-click$(0) with the matching item to insert one stack$(li)$(thing)Double right-click$(0) (within ~10t) to drain ALL matching stacks from your inventory$(li)Auto-imprint on empty drawer$(0)$(br)$(bold)Extracting$(0) (left-click): $(li)$(thing)Left-click$(0) to take one item (tap or hold)$(li)$(thing)Shift-left-click$(0) to take one full stack", "", "", "", "", "", "", ""]),
            Localized(["Behavior follows the classic Storage Drawers convention: $(thing)left = take, right = put$(0).$(br2)An imprinted drawer cannot be broken by tapping it - $(thing)clear the imprint first$(0) (shift-right-click empty hand), then break normally. The drawer drops a stamped item preserving its imprint when silk-touched.", "", "", "", "", "", "", ""]),
        ],
        recipe: Some("storagenetwork:drawer"),
    },
    ReleasedEntry {
        path: "exchange", parent: "blocks", links: &[],
        title: Localized(["Network Exchange Interface", "", "", "Interfaccia di scambio di rete", "交換インターフェイス", "Interface de Troca de Rede", "Интерфейс расширения сети", "Інтерфейс обміну мережі"]),
        pages: &[
            Localized(["This exposes the network as an inventory interface.  For example, the AE2 mod has a ME Storage Bus that will connect to this, so the entire simple storage network can be accessed through your AE2 system.  A Hopper below will export arbitrary items.  Try this with other storage mods!  ", "", "", "Questo espone la rete e agisce come un controllore per altri sistemi di automazione o soluzioni di archiviazione.  Per esempio, una normale tramoggia posizionata puntando a un'interfaccia di scambio in una rete, e inserirà gli oggetti in slot di rete validi come normale, simile al $(l:import_kabel)Cavo di importazione$(/l).  Una tramoggia qui sotto esporrà oggetti arbitrari.  Prova questo con altre mod di archiviazione!  ", "このブロックを経由して、ネットワークを他の自動化システムや倉庫システムに公開することができ、その場合このブロックはそれらに対するコントローラとして振舞います。例えば、バニラのホッパーをネットワーク上の交換インターフェイスに向けて設置すると、$(l:import_kabel)入力ケーブル$(/l)と同じようにアイテムを追加できます。下に設置したホッパーは任意のアイテムを出力します。他の倉庫Modと組み合わせてみてください！", "Isso expõe a rede e atua como um controlador para outros sistemas de automação ou soluções de armazenamento. Por exemplo, um Funil normal colocado apontando para uma interface de troca em uma rede e inserirá os itens em slots de rede válidos normalmente, semelhante ao $(l:import_kabel)Cabo de Importação$(/l). Um Funil abaixo exportará itens arbitrários. Experimente isso com outros mods de armazenamento!  ", "Это открывает доступ к сети и действует как контроллер для других систем автоматизации или систем хранения. Например, обычная воронка, поставленная на интерфейс в сети, будет помещать предметы в сеть, аналогично $(l:import_kabel)кабелю импорта$(/l). Воронка внизу будет брать произвольные предметы. Попробуйте это с другими модами хранения!", "Цей блок відкриває мережу і діє як контролер для інших систем автоматизації або рішень для зберігання.  Наприклад, звичайна воронка, розміщена на інтерфейсі обміну в мережі, буде вставляти предмети у відповідні мережеві слоти, як зазвичай, подібно до $(l:import_kabel)імпорт кабелю$(/l).  Воронка нижче дозволить експортувати довільні предмети.  Спробуйте це з іншими модами на сховища!  "]),
        ],
        recipe: Some("storagenetwork:exchange"),
    },
    ReleasedEntry {
        path: "cradle", parent: "blocks", links: &[],
        title: Localized(["Network Storage Cradle", "", "", "", "", "", "", ""]),
        pages: &[
            Localized(["Holds up to 9 storage-bearing items at once and exposes their internal storage to the network. Drop in shulker boxes (or anything else that holds items) and their slots become part of the network's pool. Each held item contributes its own capacity.", "", "", "", "", "", "", ""]),
            Localized(["$(l:storage_kabel)Link Cables$(/l) and the cradle are siblings - both are network-storage providers. You don't need a Link Cable touching the cradle; the cradle wires itself into the network through any adjacent $(l:kabel)cable$(/l) or network block.", "", "", "", "", "", "", ""]),
            Localized(["Compatible storage items:$(br)- Vanilla shulker boxes$(br)- Anything exposing the item-handler capability$(br)- Applied Energistics 2 storage cells$(br)- Refined Storage disks$(br2)Break the cradle to retrieve every held item with its contents intact.", "", "", "", "", "", "", ""]),
        ],
        recipe: Some("storagenetwork:cradle"),
    },
    ReleasedEntry {
        path: "receiver", parent: "blocks", links: &[],
        title: Localized(["Sub-Network Receiver", "", "", "", "", "", "", ""]),
        pages: &[
            Localized(["$(item)Network Receivers$(0) are remote access points for a Storage Network Root. Right-click an existing $(l:master)Root$(/l) with an unbound receiver in hand to stamp the Root's coordinates and dimension into the item. Place the bound receiver anywhere - including in other dimensions - and attach cables to it as you would to the Root itself.  Items in storage attached on the receiver side join the same network pool as the Root's local storage.", "", "", "", "", "", "", ""]),
            Localized(["A receiver only acts as a bridge while its bound Root is loaded. If the Root's chunk unloads, the receiver-side cables go dormant. The receiver GUI shows the current state: $(bold)Active$(0), $(bold)Dormant$(0) (Root unloaded), or $(bold)Unbound$(0).", "", "", "", "", "", "", ""]),
            Localized(["To keep both the receiver and the Root loaded while you're away, slot a $(l:chunkload_upgrade)Chunkload Upgrade$(/l) into the receiver's GUI. No fuel cost.  To rebind a receiver to a different Root, break it and place a new bound copy.", "", "", "", "", "", "", ""]),
            Localized(["$(bold)Silk Touch tip:$(0) breaking a bound receiver with a Silk Touch tool drops it $(italic)still bound$(0) to its current Root. Place it elsewhere and it picks the network up where it left off - no need to revisit the Root to rebind.  Any installed $(l:chunkload_upgrade)Chunkload Upgrade$(/l) drops separately as a normal item.", "", "", "", "", "", "", ""]),
        ],
        recipe: Some("storagenetwork:receiver"),
    },
    ReleasedEntry {
        path: "kabel", parent: "cables", links: &[],
        title: Localized(["Network Cable", "Netzwerkkabel", "Hálózati kábel", "Cavo di rete", "ネットワークケーブル", "Cabo de Rede", "Сетевой кабель", "Кабель"]),
        pages: &[
            Localized(["Network cable basic only connects to network blocks. All cables accept facades: sneak + left-click with a block to apply it as a facade, or sneak + left-click with an empty hand to clear it.", "", "", "Il cavo di rete di base si collega solo ai blocchi della rete", "基本のネットワークケーブルで、ネットワーク系ブロックにのみ接続します。", "O Cabo de Rede se conecta apenas a blocos da rede", "Подключается только к блокам сети.", "Основний мережевий кабель підключається лише до мережевих блоків."]),
        ],
        recipe: Some("storagenetwork:kabel"),
    },
    ReleasedEntry {
        path: "storage_kabel", parent: "cables", links: &[],
        title: Localized(["Link Cable", "Verbindungskabel", "Kapcsoló kábel", "Cavo di collegamento", "リンクケーブル", "Cabo de Ligação", "Кабель связи", "Мережевий кабель"]),
        pages: &[
            Localized(["Each Link Cable connects one inventory to the network.  These are the main connection point for inventories in your network, with no controls for priority or automation.  Upgrade to  $(l:filter_kabel)Filtered version$(/l) ", "", "", "Ogni cavo di collegamento collega un inventario alla rete.  Questi sono il punto di connessione principale per gli inventari nella tua rete, senza controlli di priorità o di automazione.  Potenziamento alla $(l:filter_kabel)versione filtrata$(/l) ", "コンテナ1つをネットワークに接続します。これはコンテナがネットワークに接続する主要なポイントで、優先度付け、自動化のための何の制御も行われません。$(l:filter_kabel)フィルタリング版$(/l)に強化できます。", "Cada Cabo de Ligação conecta um inventário à rede. Estes são os principais pontos de conexão para estoques em sua rede, sem controles de prioridade ou automação. Atualizar para a  $(l:filter_kabel)versão Filtrada$(/l) ", "Подключает один инвентарь к сети. Является основной точкой подключения инвентарей к сети, без управления приоритетом или автоматизации. Улучшается до $(l:filter_kabel)фильтрующей версии$(/l).", "Кожен мережевий кабель підключає лише один інвентар до мережі. Це основна точка з'єднання для інвентарю у вашій мережі, без керування пріоритетом або автоматизацією. Перегляньте покращення до $(l:filter_kabel)версії з фільтром$(/l), для більшої автоматизації. "]),
        ],
        recipe: Some("storagenetwork:storage_kabel"),
    },
    ReleasedEntry {
        path: "filter_kabel", parent: "cables", links: &[],
        title: Localized(["Filtered Link Cable", "Gefiltertes Verbindungskabel", "Szűrt hálózati kábel", "Cavo di collegamento filtrato", "フィルタリングされたリンクケーブル", "Cabo de Ligação com Filtro", "Фильтрующей кабель связи", "Мережевий кабель з фільтром"]),
        pages: &[
            Localized(["Each Link Cable connects one inventory to the network.  Has priority settings for sort order among other export cables, and accepts upgrades.  ", "", "", "Ogni cavo di collegamento collega un inventario alla rete.  Ha impostazioni di priorità per l'ordinamento tra gli altri cavi di esportazione e accetta gli aggiornamenti.  ", "コンテナ1つをネットワークに接続します。出力ケーブルとの間で優先度を設定できます。各種強化ができます。", "Cada Cabo de Ligação conecta um inventário à rede. Possui configurações de prioridade para ordem de classificação entre outros cabos de exportação e aceita atualizações.  ", "Каждый такой кабель подключает один инвентарь к сети. Имеет настройки приоритета для порядка сортировки среди других экспортных кабелей и поддерживает улучшения.", "Кожен мережевий кабель підключає лише один інвентар до мережі. Має пріоритетні налаштування порядку сортування серед інших експортних кабелів і приймає покращення.  "]),
        ],
        recipe: Some("storagenetwork:filter_kabel"),
    },
    ReleasedEntry {
        path: "import_kabel", parent: "cables", links: &[],
        title: Localized(["Import Cable", "Importkabel", "Import kábel", "Cavo di importazione", "入力ケーブル", "Cabo de Importação", "Кабель импорта", "Імпорт кабель"]),
        pages: &[
            Localized(["These constantly import from the connected inventory into the network.  Upgrade to  $(l:import_filter_kabel)filtered version$(/l) for more automation", "", "", "Questi importano costantemente dall'inventario collegato nella rete.  Potenzia a $(l:import_filter_kabel)versione filtrata$(/l) per una maggiore automazione", "接続されたコンテナからネットワークにアイテムを入力し続けます。自動化のため、$(l:import_filter_kabel)フィルタリング版$(/l)に強化できます。", "Eles importam constantemente do inventário conectado para a rede..  Atualizar para a  $(l:import_filter_kabel)filtered version$(/l) for more automation", "Импортирует предметы из подключённого инвентаря в сеть. Улучшается до $(l:import_filter_kabel)фильтрующей версии$(/l) для большей автоматизации.", "Вони постійно імпортують з підключеного інвентарю в мережу. Оновіть до $(l:import_filter_kabel)версії з фільтром$(/l) для більшої автоматизації"]),
        ],
        recipe: Some("storagenetwork:import_kabel"),
    },
    ReleasedEntry {
        path: "import_filter_kabel", parent: "cables", links: &[],
        title: Localized(["Filtered Import Cable", "", "Szűrt importáló kábel", "Cavo di importazione filtrato", "フィルタリングされた入力ケーブル", "Cabo de Importação com Filtro", "Фильтрующий кабель импорта", "Імпорт кабель з фільтром"]),
        pages: &[
            Localized(["These constantly import from the connected inventory into the network.  They can be customized with upgrades, an item filter, and redstone controls in the GUI control screen.  Item Filter Allow means only items matching the filter will pass, Ignore mode means pull anything but ignore what is in the list.  Importing the filter wipes and replaces it with inventory contents", "", "", "Questi importano costantemente dall'inventario collegato nella rete.  Possono essere personalizzati con potenziamenti, un filtro per gli oggetti e controlli redstone nella schermata di controllo della GUI. Il filtro Permetti oggetti significa che solo gli oggetti che corrispondono al filtro passeranno, Modalità Ignora significa tirare qualsiasi cosa ma ignorare ciò che è nella lista.  Importare il filtro lo cancella e lo sostituisce con il contenuto dell'inventario", "接続されたコンテナからネットワークにアイテムを入力し続けます。GUI制御画面から、強化、アイテムフィルタ、レッドストーン制御などのカスタマイズが可能です。アイテムフィルタの「許可」モードはフィルタリングに合う適合するアイテムが通過することを意味し、「無視」モードはリスト内にあるアイテム以外が通過することを意味します。フィルターワイプをインポートすると、そのインベントリ内容と置き換えられます。", "Eles são importados constantemente do inventário conectado para a rede.  Eles podem ser personalizados com atualizações, um filtro de item e controles redstone na tela de controle da GUI. Permitir filtro de item significa que apenas os itens que correspondem ao filtro serão aprovados, o modo Ignorar significa puxar qualquer coisa, mas ignorar o que está na lista. Importar o filtro limpa e substitui pelo conteúdo do inventário", "Импортирует предметы из подключённого инвентаря в сеть. В интерфейсе может быть настроен с помощью улучшений, указания фильтра и управляться сигналом красного камня. Разрешающий список означает, что только указанные предметы будут проходить, а запрещающий список означает, что можно брать любые предметы, кроме указанных. При импорте фильтр стирается и заменяется содержимым инвентаря.", "Вони постійно імпортують з підключеного інвентарю в мережу. Їх можна налаштувати за допомогою покращень, фільтра предметів, і редстоуну на екрані керування. Фільтр ''білий список'' означає, що пропускатимуться лише ті предмети, які відповідають фільтру, а режим ''чорний список'' означає, що можна витягувати все, але ігнорувати те, що є у списку. Імпорт фільтра витирає і замінює його вмістом інвентарю"]),
        ],
        recipe: Some("storagenetwork:import_filter_kabel"),
    },
    ReleasedEntry {
        path: "export_kabel", parent: "cables", links: &[],
        title: Localized(["Export Cable", "Exportkabel", "Export kábel", "Cavo di esportazione", "出力ケーブル", "Cabo de Exportação", "Кабель экспорта", "Експорт кабель"]),
        pages: &[
            Localized(["While connected to an inventory, these export items from the network to the target inventory.  Has priority settings for sort order among other export cables, and optional redstone control.  Accepts upgrades.  ", "", "", "Mentre è collegato a un inventario, esporta gli oggetti dalla rete all'inventario di destinazione.  Ha impostazioni di priorità per l'ordine di ordinamento tra gli altri cavi di esportazione, e un controllo opzionale della redstone.  Accetta gli aggiornamenti.  ", "コンテナに接続している間、ネットワークからそのコンテナにアイテムを出力します。出力ケーブル同士で優先度を設定でき、オプションでレッドストーン信号の出力も可能です。各種強化ができます。", "Enquanto conectados a um estoque, esses itens exportam da rede para o estoque de destino. Possui configurações de prioridade para ordem de classificação entre outros cabos de exportação e controle redstone opcional. Aceita atualizações.  ", "При подключении к инвентарю - экспортирует предметы из сети в целевой инвентарь. Имеет настройки приоритета для порядка сортировки среди других кабелей экспорта, а также возможность управления сигналом красного камня. Поддерживает улучшения.", "Підключені до інвентарю, вони експортують предмети з мережі до цільового інвентарю. Має пріоритетні налаштування порядку сортування серед інших експортних кабелів, а також опціональний контроль редстоуну. Приймає покращення.  "]),
        ],
        recipe: Some("storagenetwork:export_kabel"),
    },
    ReleasedEntry {
        path: "process_kabel", parent: "cables", links: &[],
        title: Localized(["Processing Cable", "erarbeitungskabel", "Feldolgozó kábel", "", "", "", "", ""]),
        pages: &[
            Localized(["Automates a processing machine such as a furnace.  Each cycle, the network sends configured ingredients into the target block on the input face, then waits for the recipe results and pulls them back into the network from the output face.  Configure ingredients (left grid) and outputs (right grid), the request count, the input/output faces, and the redstone toggle in the GUI.", "", "", "", "", "", "", ""]),
        ],
        recipe: Some("storagenetwork:process_kabel"),
    },
    ReleasedEntry {
        path: "inventory_remote", parent: "remotes", links: &[],
        title: Localized(["Storage Remote", "", "Távirányító", "Telecomando di archiviazione", "リモートインベントリ", "Dispositivo Remoto de Armazenamento", "Беспроводной терминал", "Пульт зберігання"]),
        pages: &[
            Localized(["Full remote network access, not limited by range or dimension.  Similar to the $(l:inventory)Storage Inventory$(/l).  Open this also using the Key Binding", "", "", "Accesso completo alla rete a distanza, non limitato dalla portata o dalla dimensione.  Simile a $(l:inventario)Inventario di archiviazione$(/l).  Puoi aprirlo anche usando il tasto associato.", "マネージャに使用することでネットワークを登録します。距離とディメンジョンに関係なく、遠隔で$(l:inventory)ネットワークインベントリ$(/l)と同様のネットワークへの完全なアクセスを提供します。ホットキーから開くことも可能です。", "Acesso remoto total à rede, não limitado por alcance ou dimensão. Semelhante ao $(l:inventory)Inventário de Armazenamento$(/l)", "Полный удалённый доступ к сети, не ограниченный диапазоном или измерением. Похож на $(l:inventory)терминал$(/l). Также открывается привязанной клавишей.", "Повний віддалений доступ до мережі, не обмежений діапазоном або виміром. Подібний до $(l:inventory)інвентарю зберігання$(/l). Також можна відкрити гарячою клавішою."]),
        ],
        recipe: Some("storagenetwork:inventory_remote"),
    },
    ReleasedEntry {
        path: "crafting_remote", parent: "remotes", links: &[],
        title: Localized(["Crafting Remote", "", "Távirányító barkácsolóval", "Telecomando di fabbricazione", "リモートテーブル", "Dispositivo Remoto de Fabricação", "Беспроводной терминал создания", "Пульт створення"]),
        pages: &[
            Localized(["Full network access, not limited by range or dimension.  Has an integrated crafting grid.  Similar to the $(l:request)Request Table$(/l)", "", "", "Accesso completo alla rete, non limitato dalla portata o dalla dimensione.  Ha una griglia di fabbricazione integrata.  Simile al $(l:request)Tavolo di richiesta$(/l)", "マネージャに使用することでネットワークを登録します。距離とディメンジョンに関係なく、遠隔で$(l:request)ネットワークテーブル$(/l)と同様のアクセスとクラフトを提供します。", "Acesso total à rede, não limitado por alcance ou dimensão. Possui uma grade de fabricação integrada. Semelhante à $(l:request)Tabela de Solicitação$(/l)", "Полный удалённый доступ к сети, не ограниченный диапазоном или измерением. Имеет встроенный верстак. Похож на $(l:request)терминал крафта$(/l).", "Повний віддалений доступ до мережі, не обмежений діапазоном або виміром. Має в собі сітку створення. Подібний до $(l:request)столу створення$(/l). Також можна відкрити гарячою клавішою."]),
        ],
        recipe: Some("storagenetwork:crafting_remote"),
    },
    ReleasedEntry {
        path: "expanded_remote", parent: "remotes", links: &[],
        title: Localized(["Expanded Remote", "", "", "", "", "", "", ""]),
        pages: &[
            Localized(["If this is unuseable for you set your GUI SCALE to a lower number.  May only work with large scale monitor resolutions.  Full remote network access, not limited by range or dimension.  Similar to the $(l:inventory)Storage Inventory$(/l).  Open this also using the Key Binding", "", "", "", "", "", "", ""]),
        ],
        recipe: Some("storagenetwork:expanded_remote"),
    },
    ReleasedEntry {
        path: "collector_remote", parent: "remotes", links: &[],
        title: Localized(["Network Collector Remote", "", "", "Raccoglitore di rete remoto", "自動転送機", "Dispositivo Remoto Coleta", "Беспроводной сборщик", "Пульт збору"]),
        pages: &[
            Localized(["Bind this to the network as normal.  This remote works anywhere in your inventory (including curios but not ender chest), no need to hold it in hand or hotbar.  When you pickup any item, this will insert that item into the network if possible", "", "", "Collegalo alla rete come al solito.  Questo telecomando funziona ovunque nel vostro inventario (inclusi gli slot curios ma non in un baule omega), non c'è bisogno di tenerlo in mano o nella hotbar.  Quando raccogli un qualsiasi oggetto, questo lo inserirà nella rete, se possibile.", "マネージャに使用することでネットワークを登録します。どんなアイテムを回収した時でも、ネットワークにそのアイテムを収納しようと試みます。これは(curiosを含みますがエンダーチェストを除き)どこでも機能し、手やホットバーに保持する必要もありません。", "Vincule-o à rede normalmente. Este dispositivo remoto funciona em qualquer lugar em seu inventário, sem necessidade de segurá-lo na mão ou hotbar. Quando você pegar qualquer item, esse item será inserido na rede, se possível.", "Сборщик привязывается как обычный беспроводной терминал. Работает в любом месте вашего инвентаря (включая текущее, но не в Энедер-сундуке), нет необходимости держать его в руке или на панели быстрого доступа. Когда вы подбираете какой-либо предмет, сборщик передаёт предмет в сеть, если это возможно.", "Підключіть його до мережі, як зазвичай. Цей пульт працює будь-де у вашому інвентарі (включно з curios, але не зі скринею Енду), його не потрібно тримати в руці або на гарячій панелі. Коли ви візьмете будь-який предмет, він вставить його у мережу, якщо це можливо."]),
        ],
        recipe: Some("storagenetwork:collector_remote"),
    },
    ReleasedEntry {
        path: "picker_remote", parent: "remotes", links: &[],
        title: Localized(["Network Picker Remote", "", "", "Selettore di rete remoto", "ブロック抽出機", "Dispositivo Remoto Seleção", "Беспроводной получатель", "Пульт вибору"]),
        pages: &[
            Localized(["This remote binds as normal but does not have a screen.  Instead, tap this item in the world on a block.  This will request either 1 or a full stack of that block, depending on if you are crouching.  ", "", "", "Questo telecomando si lega come normale, ma non ha uno schermo.  Invece, tocca questo oggetto nel mondo su un blocco.  Questo richiederà 1 o una pila completa di quel blocco, a seconda che tu sia accovacciato.  ", "このブロックはマネージャにバインドできますが、専用の画面を持っていません。代わりに、ブロックに対して使用するとネットワークから同種のブロックを取得します。通常1スタック、しゃがみ状態で1つです。", "Este dispositivo remoto liga normalmente, mas não tem uma tela. Em vez disso, toque este item em um bloco. Isso solicitará um bloco ou uma stack completo desse bloco, dependendo se você estiver agachado.  ", "Получатель привязывается как обычный беспроводной терминал, но не имеет интерфейса. Вместо этого нажмите этим предметом в мире на блок.  В зависимости от того, крадётесь вы или нет, вы получите один блок или стек блоков.", "Цей пульт прив'язується як звичайний, але не має екрана. Замість цього торкніться цим предметом блока. Буде запитано або 1, або повний стос цього блоку, залежно від того, чи ви присідаєте.  "]),
        ],
        recipe: Some("storagenetwork:picker_remote"),
    },
    ReleasedEntry {
        path: "builder_remote", parent: "remotes", links: &[],
        title: Localized(["Network Builder Remote", "", "", "Costruttore di rete remoto", "自動建設", "Dispositivo Remoto de Construção", "Беспроводной строитель", "Пульт мережі"]),
        pages: &[
            Localized(["This remote binds as normal but does not have a screen.  Instead, it searches for the block you clicked on, and tries to build a copy of it using a matching item in the network", "", "", "Questo telecomando si collega normalmente, ma non ha uno schermo.  Invece, cerca il blocco su cui avete cliccato e cerca di costruirne una copia usando un elemento corrispondente nella rete", "このブロックはマネージャにバインドできますが、専用の画面を持っていません。代わりに、アイテム使用で登録したブロックと同種のブロックを使用時にネットワークから取り出し、その場に設置しようと試みます。", "Este dispositivo remoto liga normalmente, mas não tem uma tela. Em vez disso, ele procura o bloco em que você clicou e tenta construí-lo usando um item correspondente na rede", "Строитель привязывается как обычный беспроводной терминал, но не имеет интерфейса. Вместо этого он ищет блок, на который вы нажали, и пытается создать его копию, используя соответствующий предмет в сети.", "Цей пульт прив'язується як звичайний, але не має екрана. Замість цього він шукає блок, на який ви натиснули, і намагається створити його копію, використовуючи відповідний предмет у мережі."]),
        ],
        recipe: Some("storagenetwork:builder_remote"),
    },
    ReleasedEntry {
        path: "speed_upgrade", parent: "upgrades", links: &[],
        title: Localized(["Speed Upgrade", "", "Gyorsaság fejlesztés", "Potenziamento velocità", "速度強化", "Atualização de Velocidade", "Улучшение: §3Скорость", "Покращення швидкості"]),
        pages: &[
            Localized(["This upgrade can be placed in cables.  Increases the speed of imports, which normally do not happen every tick. by decreasing the tick delay between operations.  Will cause any Slowness upgrades to be ignored if both are present.  ", "", "", "Questo aggiornamento può essere inserito nei cavi.  Aumenta la velocità delle importazioni, che normalmente non avvengono ogni tick", "ケーブル上に配置し、アイテムの搬入速度を上げます。通常搬入処理は毎tick行われるわけではありませんが、処理間のtick遅延を減少させる効果があります。速度低下と同時に配置されている場合、速度低下が無効化されます。", "Esta atualização pode ser colocada em cabos. Aumenta a velocidade das importações, o que normalmente não acontece a cada tick", "Это улучшение может быть размещено в кабелях. Увеличивает скорость импорта, который обычно происходит не каждый тик, уменьшая задержку между операциями. Игнорирует все улучшения 'Замедление', если оба установлены.", "Це покращення може бути розміщена в кабелях. Збільшує швидкість імпорту, який зазвичай не відбувається кожен тік. Внаслідок зменшення затримки між операціями. Призведе до ігнорування будь-яких покращень повільності, якщо вони обидва присутні.  "]),
        ],
        recipe: Some("storagenetwork:speed_upgrade"),
    },
    ReleasedEntry {
        path: "slow_upgrade", parent: "upgrades", links: &[],
        title: Localized(["Slowness Upgrade", "", "", "", "速度低下", "", "Улучшение: §3Замедление", "Покращення повільності"]),
        pages: &[
            Localized(["This upgrade can be placed in the import or exporting cables.  Increases ticks between each operation which slows down the overall process. ", "", "", "", "入力ケーブル・出力ケーブルに設置可能です。ケーブルの処理間tick遅延を増加させます。", "", "Это улучшение может быть размещено в кабелях импорта или экспорта. Увеличивает тики между каждой операцией, что замедляет общий процесс.", "Це оновлення можна розмістити в кабелях імпорту або експорту. Збільшує час між операціями, що сповільнює загальний процес. "]),
        ],
        recipe: Some("storagenetwork:slow_upgrade"),
    },
    ReleasedEntry {
        path: "stack_upgrade", parent: "upgrades", links: &[],
        title: Localized(["Stack Upgrade", "", "Halmozási fejlesztés", "Potenziamento stack", "転送量強化", "Atualização de Stack", "Улучшение: §3Стек", "Покращення стосу"]),
        pages: &[
            Localized(["This upgrade can be placed in the import or exporting cables.  Increases it to pulling a full stack up to 64 every time the cable fires, instead of 4", "", "", "Questo potenziamento può essere inserito nei cavi di importazione o di esportazione.  Aumenta la capacità di prendere una pila completa fino a 64 ogni volta che il cavo si accende, invece di solo alcuni oggetti", "入力ケーブル・出力ケーブルに設置可能です。ケーブルが機能した時に転送するアイテムの数を、デフォルトの4ではなくフルスタックの64にします。", "Esta atualização pode ser colocada nos cabos de importação ou exportação. Aumenta para puxar um stack completo de até 64 toda vez que o cabo dispara, em vez de apenas alguns itens", "Это улучшение может быть размещено в кабелях импорта или экспорта. Увеличивает количества извлекаемых или получаемых за раз предметов до 64.", "Це покращення можна встановити на кабелі імпорту або експорту. Дозволяє витягувати повний стос до 64 щоразу, коли кабель працює, замість 4"]),
        ],
        recipe: Some("storagenetwork:stack_upgrade"),
    },
    ReleasedEntry {
        path: "single_upgrade", parent: "upgrades", links: &[],
        title: Localized(["Singleton Upgrade", "", "", "", "転送量低下", "", "Улучшение: §3Один предмет", "Покращення одиниць"]),
        pages: &[
            Localized(["This upgrade can be placed in the import or exporting cables.  Decreases it to pulling 1 every time the cable fires instead of 4. Will override the Stack upgrade if both are present", "", "", "", "入力ケーブル・出力ケーブルに設置可能です。ケーブルが機能した時に転送するアイテムの数を、デフォルトの4ではなく1にします。転送量強化と同時に配置すると、こちらが優先されます。", "", "Это улучшение может быть размещено в кабелях импорта или экспорта. Уменьшает количества извлекаемых или получаемых за раз предметов до 1. Отменяет улучшение: запасы, если оба присутствуют.", "Це покращення може бути застосовано до кабелів імпорту або експорту. Зменшує його до витягування по одному кожного разу, коли працює кабель, замість 4. Замінить покращення стоса, якщо обидва присутні."]),
        ],
        recipe: Some("storagenetwork:single_upgrade"),
    },
    ReleasedEntry {
        path: "stock_upgrade", parent: "upgrades", links: &[],
        title: Localized(["Stock Upgrade", "", "Készlet fejlesztés", "Potenziamento delle scorte", "在庫維持", "Atualização de Estoque", "Улучшение: §3Запасы", "Покращення запасу"]),
        pages: &[
            Localized(["If this is in an export cable, then for each unique item in the filter, it will only export until the target inventory has less then the stack size of the filter to fill it up to the target size from the filter.  In the opposite way, Import cables with a stock upgrade will keep a consistent stock in the linked chest based, reducing it down and stopping at the filter stack sizes. ", "", "", "", "出力ケーブルに配置すると、出力先のコンテナ内の各アイテムがフィルター内の各アイテムと同じ数になるように出力されます。反対に入力ケーブルに配置すると、フィルタ内に配置されている数を接続されたコンテナ内に残すように出力されます。", "", "Если установлено в кабель экспорта, то для каждого уникального предмета в фильтре он будет экспортировать только до тех пор, пока в целевом инвентаре не останется меньше размера стека фильтра, чтобы заполнить его до целевого размера из фильтра. Кабели импорта с улучшением: Запасы будут поддерживать постоянный запас в связанном сундуке, уменьшая его и останавливаясь на размере стека фильтра.", "Якщо це експортний кабель, то для кожного унікального предмета у фільтрі він буде експортуватись лише доти, доки цільовий запас не стане меншим за розмір стоса фільтра, щоб заповнити його до цільового розміру з фільтра. І навпаки, кабелі імпорту з покращенням запасів будуть підтримувати постійний запас у пов'язаній скрині, зменшуючи його і зупиняючись на розмірах стоса фільтра. "]),
        ],
        recipe: Some("storagenetwork:stock_upgrade"),
    },
    ReleasedEntry {
        path: "operation_upgrade", parent: "upgrades", links: &[],
        title: Localized(["Operation Upgrade", "", "Művelet fejlesztés", "Potenziamento dell'operazione", "演算強化", "Atualização de Operação", "Улучшение: §3Операции", "Покращення операцій"]),
        pages: &[
            Localized(["If this is in a filtering cable with AllowMode on, it will try to import or export the exact number of items set in the filter and ignore Stack and Stock upgrades.  For example, a filter with 7 stone and 3 dirt allowed will export that many per cycle instead of the default 4. ", "", "", "", "フィルタリングされたケーブルの許可モードをONにして配置すると、スタック数・フィルタ数の強化にかかわらず、配置した数だけのアイテムを転送しようとします。例えば、石を7個と砂3つをフィルターに配置した場合、デフォルトの4個ではなく、石7個、砂3個単位で転送します。", "", "Если установлено в кабеле фильтрации с включённым разрешённым списком, он будет пытаться импортировать или экспортировать точное количество предметов, заданное в фильтре, и игнорировать обновления стека и запаса. Например, фильтр с разрешёнными 7 камнями и 3 грязью будет экспортировать столько предметов за цикл вместо 4 по умолчанию.", "Якщо фільтр знаходиться у кабелі з увімкненим режимом ''Білий список'', він намагатиметься імпортувати або експортувати точну кількість елементів, задану у фільтрі, і ігноруватиме покращення стоса і запасу.  Наприклад, фільтр, у якому дозволено 7 каменів і 3 ґрунту, експортуватиме саме стільки за цикл, а не 4 за замовчуванням. "]),
        ],
        recipe: Some("storagenetwork:operation_upgrade"),
    },
    ReleasedEntry {
        path: "void_upgrade", parent: "upgrades", links: &[],
        title: Localized(["Void Upgrade", "", "", "", "", "", "", ""]),
        pages: &[
            Localized(["Placed in an import filter cable. Whenever the network cannot accept an item that has passed the filter (works in both Allow-List and Ignore-List modes), the surplus is silently voided from the source inventory instead of being left behind. Use with care: if you do not want items destroyed, remove this upgrade, disconnect the cable, or empty the source chest.", "", "", "", "", "", "", ""]),
        ],
        recipe: Some("storagenetwork:void_upgrade"),
    },
    ReleasedEntry {
        path: "chunkload_upgrade", parent: "upgrades", links: &[],
        title: Localized(["Chunkload Upgrade", "", "", "", "", "", "", ""]),
        pages: &[
            Localized(["The $(item)Chunkload Upgrade$(0) keeps the holding cable's chunk loaded so it continues working while you're away. It can be slotted into any cable with an upgrade slot - $(l:import_kabel)Import$(/l), $(l:import_filter_kabel)Filtered Import$(/l), $(l:export_kabel)Export$(/l), and $(l:process_kabel)Processing$(/l) cables - as well as a $(l:receiver)Network Receiver$(/l).", "", "", "", "", "", "", ""]),
            Localized(["In a Receiver, this upgrade is special: it force-loads $(bold)both$(0) the receiver's chunk and the bound Root's chunk, so a cross-dim or distant subnetwork keeps running while you're elsewhere.  Removing the upgrade or breaking the block releases the load.", "", "", "", "", "", "", ""]),
        ],
        recipe: Some("storagenetwork:chunkload_upgrade"),
    },
];

const fn entries(locale: usize) -> [Entry; ENTRY_COUNT] {
    let mut entries = [const { Entry { path: "", title: "", parent: "", requires: "", links: &[] } }; ENTRY_COUNT];
    let mut i = 0;
    while i < ENTRY_COUNT {
        let entry = &RELEASED[i];
        entries[i] = Entry {
            path: entry.path,
            title: entry.title.get(locale),
            parent: entry.parent,
            requires: "",
            links: entry.links,
        };
        i += 1;
    }
    entries
}

static ENTRIES: [[Entry; ENTRY_COUNT]; LOCALES.len()] = [
    entries(0), entries(1), entries(2), entries(3), entries(4), entries(5), entries(6), entries(7),
];

static BOOKS: [Book; LOCALES.len()] = [
    Book { id: GUIDE_ID, separate_index: false, entries: &ENTRIES[0] },
    Book { id: GUIDE_ID, separate_index: false, entries: &ENTRIES[1] },
    Book { id: GUIDE_ID, separate_index: false, entries: &ENTRIES[2] },
    Book { id: GUIDE_ID, separate_index: false, entries: &ENTRIES[3] },
    Book { id: GUIDE_ID, separate_index: false, entries: &ENTRIES[4] },
    Book { id: GUIDE_ID, separate_index: false, entries: &ENTRIES[5] },
    Book { id: GUIDE_ID, separate_index: false, entries: &ENTRIES[6] },
    Book { id: GUIDE_ID, separate_index: false, entries: &ENTRIES[7] },
];

fn locale_index(locale: Option<&str>) -> usize {
    locale.and_then(locale_key)
        .and_then(|key| LOCALES.iter().position(|candidate| *candidate == key))
        .unwrap_or(0)
}

/// The stock native dialog has no Patchouli text style or inline actions.
/// Retain the visible source words and exact target IDs, including release typos,
/// and present recipe IDs separately rather than pretending to render a widget.
fn plain_page(mut rest: &str) -> String {
    let mut text = String::new();
    while let Some(start) = rest.find("$(") {
        text.push_str(&rest[..start]);
        let token = &rest[start + 2..];
        let Some((tag, after)) = token.split_once(')') else {
            text.push_str(&rest[start..]);
            return text;
        };
        match tag {
            "br" => text.push('\n'),
            "br2" => text.push_str("\n\n"),
            "li" => text.push_str("\n• "),
            "item" | "thing" | "bold" | "italic" | "0" | "/l" | "/t" => (),
            _ if tag.starts_with("l:") || tag.starts_with("t:") => {
                text.push('[');
                text.push_str(&tag[2..]);
                text.push_str("] ");
            }
            _ => {
                text.push_str("$(");
                text.push_str(tag);
                text.push(')');
            }
        }
        rest = after;
    }
    text.push_str(rest);
    text
}

fn prose(entry: &Entry, locale: usize) -> String {
    let Some(source) = RELEASED.iter().find(|source| source.path == entry.path) else {
        return String::new();
    };
    let mut body = source.pages.iter().map(|page| plain_page(page.get(locale))).collect::<Vec<_>>().join("\n\n");
    if let Some(recipe) = source.recipe {
        body.push_str("\n\nRecipe ID: ");
        body.push_str(recipe);
    }
    body
}

fn show(player: &Player<'_>, action: &str) -> bool {
    let language = player.locale();
    let locale = locale_index(language.as_deref());
    let Some(menu) = BOOKS[locale].menu_localized(
        action,
        language.as_deref(),
        |_| Visibility::Open,
        |entry| prose(entry, locale),
    ) else {
        return false;
    };
    player.show_menu(&menu);
    true
}

pub(super) fn use_item(ctx: &mut UseItem<'_>) -> UseResult {
    if ctx.item != ITEM {
        return UseResult::Pass;
    }
    if ctx
        .player
        .and_then(|entity| entity.as_player())
        .is_some_and(|player| show(&player, "storagenetwork:network_guide/entry/root"))
    {
        UseResult::Consume
    } else {
        UseResult::Fail
    }
}

pub(super) fn click(player: &Player<'_>, action: &str) {
    if !action
        .strip_prefix(GUIDE_ID)
        .is_some_and(|suffix| suffix.starts_with('/'))
    {
        return;
    }
    player.with_entity_context(|_, entity| {
        if [entity.player_selected_slot()?, 40]
            .into_iter()
            .any(|slot| entity.player_inventory_item(slot).as_deref() == Some(ITEM))
        {
            show(player, action);
        }
        Some(())
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn all_released_chapters_are_reachable_and_have_player_guidance() -> Result<(), &'static str> {
        for (locale, book) in BOOKS.iter().enumerate() {
            let mut reached = HashSet::new();
            let mut todo = vec![&book.entries[0]];
            while let Some(entry) = todo.pop() {
                assert!(reached.insert(entry.path));
                assert!(!prose(entry, locale).is_empty(), "{}", entry.path);
                assert!(entry.links.len() <= 12);
                for link in entry.links {
                    let target = book.entries.iter().find(|e| e.path == *link).ok_or("missing chapter link")?;
                    assert_eq!(target.parent, entry.path);
                    todo.push(target);
                }
            }
            assert_eq!(book.entries.len(), ENTRY_COUNT);
            assert_eq!(reached.len(), ENTRY_COUNT);
        }
        assert_eq!(RELEASED[6..].iter().map(|entry| entry.pages.len()).sum::<usize>(), 44);
        assert_eq!(RELEASED.iter().filter(|entry| entry.recipe.is_some()).count(), 30);
        Ok(())
    }

    #[test]
    fn original_page_words_links_and_recipe_identity_remain_readable() -> Result<(), &'static str> {
        let priority = &BOOKS[0].entries[8];
        assert_eq!(priority.path, "gs_priority");
        let english = prose(priority, 0);
        assert!(english.contains("smallest-prioritynodes"));
        assert!(english.contains("lowest numbers are first"));
        assert!(english.contains("[storge_kabel] Link Cables"));
        assert_eq!(plain_page("$(bold)Word$(0)$(br)$(li)$(l:wrong)Link$(/l)"), "Word\n\n• [wrong] Link");
        let builder = BOOKS[0].entries.iter().find(|e| e.path == "builder_remote").ok_or("missing builder entry")?;
        assert!(prose(builder, 0).ends_with("Recipe ID: storagenetwork:builder_remote"));
        Ok(())
    }

    #[test]
    fn localized_entries_use_released_values_with_per_key_fallback() -> Result<(), &'static str> {
        let pt = locale_index(Some("PT-br"));
        assert_eq!(pt, 5);
        assert_eq!(locale_index(Some("not_a_locale")), 0);
        assert_eq!(BOOKS[pt].entries[0].title, "Livro Guia da Rede");
        assert_eq!(BOOKS[pt].entries[8].title, "Prioridade");
        assert!(prose(&BOOKS[pt].entries[8], pt).contains("nós de menor prioridade"));
        let cradle = BOOKS[pt].entries.iter().find(|e| e.path == "cradle").ok_or("missing cradle entry")?;
        assert_eq!(cradle.title, "Network Storage Cradle");
        assert_eq!(prose(cradle, pt), prose(cradle, 0));
        Ok(())
    }
}
