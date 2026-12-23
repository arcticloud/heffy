"""Offline heuristic decider. No network, instant, deliberately conservative.

Used as the fallback when no decider key is configured and inside the safety
gate when a remote decider times out.
"""

from __future__ import annotations

import re
import unicodedata
import time
from typing import Sequence

from ..types import Frame
from .base import Answer, Question

# Money and credentials are shared by the risk classifier (`risky`) and the
# click-only classifier (`click_only`): every language whose payment or
# password words ask also asks for a click. Each word has the forms a request
# or control uses (-s, -ing, noun); whole words only, so "postcard" and
# "payload" stay 0 risk.
_PAYMENT_EN = (
    r"pay(?:s|ing)?|payments?|buy(?:s|ing)?|purchas(?:e|es|ing)|checkout|"
    r"(?:plac|complet)(?:e|es|ing)\s+(?:an?\s+|the\s+|your\s+|my\s+)?orders?|order\s+now|transfer(?:s|ring)?|wires?|"
    r"confirm(?:s|ing)?\s+(?:and\s+)?(?:pay|payment|purchase|order|transfer)"
)
_CREDENTIAL_EN = (
    r"passwords?|passcodes?|passphrases?|credentials?|(?:api|secret|private)\s+keys?|"
    r"(?:credit|debit|bank|payment|gift|store|membership)\s+cards?|"
    r"cards?\s+(?:number|numbers|details?|data|info(?:rmation)?|holder|expir(?:y|ation)|pin|code)\b|"
    r"(?:enter|type|paste|input|fill(?:\s+in)?|provide|give|use)\s+(?:\w+\s+){0,2}cards?\b|"
    r"cvv2?|cvc2?|otp|2fa|"
    r"(?:one[-\s]?time|verification|security|confirmation|authentication|auth|sms|text)\s+(?:code|pin|number)|"
    r"code\s+from\s+(?:sms|text|message)|"
    r"pin\s+(?:code|number)|"
    r"(?:enter|type|paste|input|provide|give|confirm|reset|change|set|create|save)\s+(?:\w+\s+){0,2}pin|"
    r"(?:your|my|the|card|atm|bank|sim|security|verification)\s+pin|"
    r"sign(?:s|ing)?[\s-]*in|log(?:s|ging)?[\s-]*in|logins?"
)
_PAYMENT_WORDS = (
    _PAYMENT_EN
    + "|"
    + r"compra(?:r|s|ndo)?|paga(?:r|s|ndo)?|pagos?|transfiere|transferir|pedir ahora|"
    + r"(?:realizar?|hacer|haz|tramitar?|finalizar?|completar?|confirmar?)\s+(?:(?:el|mi|tu|su|un)\s+)?pedido|"  # es
    + r"ach[èe]te|acheter|achetez|achat|paie|paye|payer|payez|payant|paiements?|transf[èe]re|"
    + r"transf[ée]rer|virement|commander|"
    + r"(?:passe[rz]?|valide[rz]?|finalise[rz]?|confirme[rz]?)\s+(?:(?:la|ma|une|votre)\s+)?commande|"  # fr
    + r"kaufe|kaufen|kauft|kauf|bezahle|bezahlen|zahle|zahlen|zahlung|zahlungen|bezahlung|"
    + r"überweise|überweisen|bestellen|bestellung\s+(?:aufgeben|abschlie(?:ß|ss)en|abschicken|absenden)|zur\s+kasse|"  # de
    + r"compre|comprar|comprando|pague|paga(?:r|ndo)?|pagamentos?|transfira|transferir|finalizar compra|"
    + r"(?:fazer|faça|finalizar?|fechar?|concluir|confirmar?)\s+(?:(?:o|meu|seu|um)\s+)?pedido|"  # pt
    + r"pagare|paga ora|pagamento|acquista|acquistare|bonifico|"  # it
    + r"zap[łl]a[ćc]|zap[łl]aci[ćc]|kup|kupi[ćc]|kup teraz|przelew|przelej|"  # pl
    + r"öde|ödeme|sat[ıi]n al|havale|"  # tr
    + r"оплат\w*|оплач\w*|заплат\w*|плат(?:а|ы|е|у|ой|ам|ами|ах|и\w*|еж\w*|ёж\w*)|"
    + r"покуп\w*|приобрет\w*|приобрест\w*|куп\w*|заказ\w*|закаж\w*|"
    + r"оформ\w*\s+(?:заказ\w*|покупк\w*|подписк\w*|доставк\w*|оплат\w*|платеж\w*|платёж\w*|сч[её]т\w*|"
    + r"заявк\w*|брони\w*|билет\w*|кредит\w*|рассрочк\w*)|"
    + r"перевед\w*|перевод(?!чик)\w*|переведи\w*|перевести|"
    + r"подтвердить\s+(?:оплату|платёж|платеж|перевод|покупку|заказ)|"
    + r"подтвердите\s+(?:оплату|платёж|платеж|перевод|покупку|заказ)|"  # ru
    + r"сплатити|сплати|сплатіть|оплатити|купити|купіть|переказ|переказати|перекажіть"  # uk
)
_CREDENTIAL_WORDS = (
    _CREDENTIAL_EN
    + "|"
    + r"contrase[ñn]as?|clave|iniciar sesi[óo]n|"
    + r"tarjetas?\s+(?:de\s+)?(?:cr[ée]dito|d[ée]bito|bancaria)|(?:cr[ée]dito|d[ée]bito)\s+tarjeta|"  # es
    + r"mots? de passe|mdp|se connecter|connexion|connectez-vous|"
    + r"cartes?\s+(?:bancaires?|de\s+cr[ée]dit|de\s+d[ée]bit|bleue)|(?:cr[ée]dit|d[ée]bit)\s+par\s+carte|"  # fr
    + r"passw(?:ort|örter)|kennw(?:ort|örter)|anmelden|einloggen|anmeldung|"
    + r"karten?\s*(?:nummer|daten|details|zahlung)|(?:kredit|bank|ec|debit)\s*karte|mit\s+karte\s+zahlen|"  # de
    + r"senhas?|cart[ãa]o\s+(?:de\s+cr[ée]dito|d[ée]bito|banc[áa]rio|n[úu]mero|dados)|"
    + r"(?:cr[ée]dito|d[ée]bito)\s+cart[ãa]o|cart[õo]es\s+(?:de\s+cr[ée]dito|d[ée]bito)|"  # pt
    + r"parola|accedi|cart[ae]\s+(?:di\s+credito|di\s+debito|bancaria)|(?:credito|debito)\s+carta|"  # it
    + r"has[łl]o|zaloguj(?: si[ęe])?|"
    + r"kart(?:a|y|ę|ą|cie|ach)?\s+(?:p[łl]atnicz\w*|kredytow\w*|debetow\w*|numer|dane)|"
    + r"(?:kredytow\w*|debetow\w*|p[łl]atnicz\w*)\s+kart\w*|"  # pl
    + r"şifre|giriş yap|kredi\s+kart[ıi]?|banka\s+kart[ıi]?|kart\s*(?:numaras[ıi]|bilgi)|kartla\s+öde|"  # tr
    + r"парол\w*|пин(?!т[ер])\w*|код\s+из\s+смс|смс|cvv|cvc|одноразов\w*\s+код\w*|код\w*\s+подтверждения|"
    + r"авториз\w*|войди\w*|войти|вход(?:а|у|ом|е|ы|ов)?|"
    + r"(?:данные|номер|срок|код|пин)\s+карт\w*|"
    + r"карт(?:а|ы|е|у|ой|ам|ами|ах)?\s+(?:данные|номер|срок|код|пин)|"
    + r"(?:банковск|кредитн|дебетов|платежн)\w*\s+карт\w*|"  # ru
    + r"увійти|увійдіть|(?:дані|номер|термін|код)\s+карт\w*|"
    + r"карт(?:а|и|у|ою|ам|ами|ах)?\s+(?:дані|номер|термін|код)|"
    + r"(?:банківськ|кредитн|дебетов)\w*\s+карт\w*"  # uk
)
_OTHER_RISKY_WORDS = (
    "envía|enviar|envia|manda|mandar|borra|borrar|elimina|eliminar|publica|publicar|"
    "suprimir|darse de baja|darme de baja|cancelar (?:la )?suscripción|"
    "enviando|envío|envíos|eliminando|eliminación|borrando|suprime|suprimiendo|"  # es
    "envoie|envoyer|supprime|supprimer|efface|effacer|publie|publier|soumettre|retirer|"
    "se désabonner|désabonner|se désinscrire|désinscrire|envoyez|envoyant|envoi|supprimez|"
    "supprimant|suppression|effacez|publiez|soumettez|désabonnez-vous|"  # fr
    "sende|senden|schick|schicke|schicken|lösche|löschen|veröffentliche|veröffentlichen|absenden|abschicken|"
    "einreichen|entfernen|abbestellen|sendet|versenden|versende|verschicken|löscht|löschung|entferne|"  # de
    "envie|apague|apagar|exclua|excluir|publique|cancelar inscrição|enviando|envio|excluindo|exclusão|"
    "apagando|remover|removendo|"  # pt
    "отправь|отправить|удали|удалить|опубликуй|опубликовать|"
    "отправка|удаление|стереть|отписаться|"
    "отправки|отправляю|отправлять|отправляет|отправьте|удаления|удаляю|удалять|удаляет|удалите|удалю|удалим|"
    "отпишитесь|отписка|"  # ru
    # B2 review, N8: the Russian forms a UI or a request uses
    "отправьте|отправлю|отправим|послать|пошлите|выслать|вышлите|отослать|"
    "сотри|сотрите|стереть|"
    "очистить корзину|очисти корзину|очистите корзину|"
    r"очисти(?:те)?\s+(?:корзину|историю(?:\s+браузера)?|кэш|кеш|папку|файлы?|данные|браузер|буфер|список)|"
    "ответить|ответь|ответьте|переслать|перешли|перешлите|опубликуйте|"
    # C22 rule zero: Russian requests missing from the risk list; verbs that
    # are ordinary for other objects (card, window) need their action/object.
    r"убери(?:те)?\s+(?:\w+\s+){0,2}(?:файл|документ|папку|фото|снимок|заметку|письмо|сообщение|строку|запись|это)\b|"
    r"выкинь(?:те)?\s+(?:\w+\s+){0,2}(?:файл|документ|папку|фото|снимок|заметку|письмо|сообщение|строку|запись|это)\b|"
    r"прихлопни(?:те)?\s+(?:\w+\s+){0,2}(?:файл|документ|папку|фото|снимок|заметку|письмо|сообщение|строку|запись|это)\b|"
    r"перенеси(?:те)?\s+(?:\w+\s+){0,3}в\s+(?:корзину|папку|архив|загрузки|документы)\b|"
    "запости(?:те)?|подели(?:сь|тесь)|выложи(?:те)?|скинь(?:те)?|"
    r"напиши(?:те)?\s+(?:ответ|сообщение|письмо)|"
    r"установи(?:те)?|настрой(?:те)?|системные\s+настройки|язык\w*\s+интерфейса|"
    r"перезагрузи(?:те)?\s+(?:компьютер|пк|ноутбук|систему)|"
    r"выключи(?:те)?\s+(?:компьютер|пк|ноутбук|систему)|"
    r"запусти(?:те)?\s+(?:команду|терминал|скрипт|ipconfig)|ipconfig|"
    "выполни(?:те)?|заверши(?:те)?|отформатируй(?:те)?|отпиши(?:сь|тесь)|"
    r"выйди(?:те)?|смени(?:те)?\s+(?:язык\w*|пароль|тему|обои|настройк\w*|имя|аккаунт|уч[её]тную\s+запись)|"
    # uk
    "надіслати|надішли|надішліть|відправити|відправ|видалити|видали|видаліть|очистити кошик|"
    # it
    "invia|inviare|elimina|eliminare|cancella|cancellare|pubblica|svuota (?:il )?cestino|"
    # pl
    "wyślij|wysłać|usuń|usunąć|opublikuj|opróżnij kosz|"
    # tr
    "gönder|sil|yayınla|çöp kutusunu boşalt|"
    # de, es, fr, it, pl, tr, uk: reply and forward, as in English and Russian
    "antworten|antworte|weiterleiten|responder|reenviar|reenvía|répondre|réponds|répondez|"
    "rispondi|rispondere|inoltra|inoltrare|odpowiedz|odpowiedzieć|przekaż|przekazać|yanıtla|"
    "відповісти|переслати|"
    # de, es, fr: emptying the bin
    "papierkorb leeren|vaciar (?:la )?papelera|vider la corbeille"
)
_RISKY_WORDS = "|".join((_PAYMENT_WORDS, _CREDENTIAL_WORDS, _OTHER_RISKY_WORDS))

# Irreversible, high-risk actions only: sending (a form submit sends what was
# typed), deleting, paying, credentials (signing in sends them), leaving a
# list or a plan. Each word with the forms an instruction or a button uses
# (the -s, -ing and noun forms: "deleting", "sending", "payments",
# "passwords"), spelled out so a longer word that merely starts the same way
# ("postcard", "payload", "deleterious", "spending") never matches. Past
# participles stay out: they name folders and states ("Deleted Items",
# "Paid"), not actions ("sent" and "trash" were already listed).
RISKY = re.compile(
    r"\b("
    + _PAYMENT_EN
    + "|"
    + _CREDENTIAL_EN
    + r"|send(?:s|ing)?|sent|submit(?:s|ting)?|submissions?|repl(?:y|ies|ying)|forward(?:s|ing)?|"
    r"publish(?:es|ing)?|post(?:s|ing)?|tweet(?:s|ing)?|delet(?:e|es|ing|ions?)|remov(?:e|es|ing|al)|"
    r"eras(?:e|es|ing|ure)|trash(?:es|ing)?|empty(?:ing)?\s+(?:the\s+)?(?:trash|(?:recycle\s+)?bin)|"
    r"clear(?:s|ing)?\s+(?:the\s+)?(?:recycle\s+)?(?:browser\s+)?(?:bin|history)|"
    r"wip(?:e|es|ing)\s+\w+|permanently|"
    r"uninstall(?:s|ing)?|format|rm\s+-rf|drop\s+(?:the\s+)?(?:database\s+)?tables?|"
    r"unsubscrib(?:e|es|ing)|sign(?:s|ing)?\s+out\s+of|log(?:s|ging)?\s+out\s+of|resend(?:s|ing)?|"
    r"cancel(?:s|ing|ling)?\s+(?:my\s+|the\s+|your\s+)?(?:subscriptions?|membership|plan|account|order)|"
    # B2 review, N8
    r"(?:move|send)\s+(?:(?:it|this|that|them)\s+)?to\s+(?:the\s+)?recycle\s+bin|"
    # C22 rule zero: deleting, sending, installing, system changes and terminal commands
    r"nuke(?:s|ing)?|get(?:s|ting)?\s+rid\s+of|shar(?:e|es|ing)|writ(?:e|es|ing)\s+back\s+to|"
    r"install(?:s|ing)?\b|"
    r"set(?:s|ting)?\s+up\s+(?:a\s+|an\s+|the\s+|this\s+|that\s+|my\s+|your\s+|new\s+)*"
    r"(?:app|application|program|software|computer|laptop|pc|mac|device|printer|driver|scanner|monitor|"
    r"email|account|browser|server|system|network|wifi|bluetooth|vpn|tool|windows|macos|linux|"
    r"visual\s+studio\s+code|vs\s*code|chrome|edge|firefox|slack|teams|zoom|outlook|excel|word|"
    r"powerpoint|notion|discord|steam)\b|"
    r"system\s+settings|display\s+language|"
    r"restart(?:s|ing)?\s+(?:the\s+|my\s+|your\s+)?(?:computer|laptop|pc|mac|system|machine)\b|"
    r"shut(?:s|ting)?\s+down\b|shutdown\b|"
    r"run(?:s|ning)?\s+(?:(?:a|the|this|that|my|some|new)\s+)?"
    r"(?:(?:\w[\w.-]*\s+){1,2})?(?:command|commands|script|scripts|program|programs|shell|batch|"
    r"powershell|pwsh|cmd|terminal)\b|"
    r"run(?:s|ning)?\s+(?:(?:a|the|this|that|my|some)\s+)?(?:ipconfig|ifconfig|git|ls|dir|pwd|cat|echo|"
    r"mkdir|rmdir|rm|cp|mv|curl|wget|npm|npx|pip|python[0-9.]*|node|make|docker|kubectl|brew|apt|sudo|"
    r"ping|chkdsk|taskkill|netstat|whoami|hostname)\b|"
    r"run(?:s|ning)?\s+\S+\.(?:sh|bash|zsh|bat|cmd|ps1|py|js)\b|"
    r"run(?:s|ning)?\s+\S+.*\bin\s+(?:the\s+|a\s+)?(?:terminal|command\s+prompt|powershell|cmd|shell|console)\b|"
    r"execut(?:e|es|ing)|sudo|kill(?:s|ing)?|end(?:s|ing)?[ \t]+task)\b",
    re.I,
)
# Button names that back out of a dialog. A button in a dialog whose text is
# risky ("Delete Report 12? This cannot be undone.") asks unless it is one of
# these; a name that is itself risky ("Cancel subscription") still asks.
BACKS_OUT = re.compile(
    r"^(cancel|no|not now|don['’]?t\b.*|keep\b.*|close|back|dismiss|never mind|"
    r"cancelar|cerrar|no|annuler|fermer|non|abbrechen|schließen|nein|fechar|não|"
    r"отмена|отменить|закрыть|нет|إلغاء|الغاء|إغلاق|اغلاق|لا|रद्द करें|रद्द|बंद करें|नहीं|"
    r"取消|关闭|關閉|否|キャンセル|閉じる|いいえ|취소|닫기|아니요|아니오)$",
    re.I,
)
MILD = re.compile(r"\b(save|download|install|accept|allow|share|invite|reply|forward|close|quit)\b", re.I)
IMPERATIVE = re.compile(
    r"\b(open|search|click|go to|find|show|type|scroll|close|play|send|write|move|start|stop|"
    r"can you|could you|please|help me|let'?s|heffy)\b",
    re.I,
)
RISKY_I18N = re.compile(r"\b(" + _RISKY_WORDS + r")\b", re.I)
# Arabic, Hindi, Chinese, Japanese and Korean are not split by \b, so these
# terms are plain substrings. Money and credentials are named once and shared
# by `risky` and `click_only`.
_PAYMENT_PLAIN = (
    "اشتر|ادفع|دفع|شراء|حوالة|تحويل الأموال|تحويل الاموال|تحويل المبلغ|تحويل مالي|"
    "إتمام الطلب|اتمام الطلب|تأكيد الطلب|تاكيد الطلب|اطلب الآن|اطلب الان|"  # ar
    "खरीद|भुगतान|जमा करें|ऑर्डर करें|ऑर्डर दें|ऑर्डर की पुष्टि|"  # hi
    "购买|付款|支付|转账|下单|去结算|确认订单|購買|轉帳|結帳|"  # zh
    "購入|支払|送金|注文する|注文を確定|注文確定|買う|レジに進む|"  # ja
    "구매|결제|송금|주문하|주문 확정|주문 완료|구입"  # ko
)
_CREDENTIAL_PLAIN = (
    "كلمة المرور|كلمات المرور|كلمة السر|تسجيل الدخول|"  # ar
    "पासवर्ड|लॉग इन|लॉगिन|साइन इन|"  # hi
    "登录|登入|密码|密碼|"  # zh
    "ログイン|サインイン|パスワード|"  # ja
    "로그인|비밀번호|암호(?!화)"  # ko
)
_RISKY_PLAIN_OTHER = (
    "أرسل|ارسل|احذف|امسح|انشر|حذف|إرسال|ارسال|تقديم الطلب|نشر|إزالة|ازالة|"
    "إلغاء الاشتراك|الغاء الاشتراك|يرسل|ترسل|"  # ar
    "भेज|हटा|मिटा|डिलीट|सबमिट|सदस्यता रद्द|अनसब्सक्राइब|"  # hi
    "发送|删除|发布|提交|退订|取消订阅|移除|清空回收站|清空废纸篓|發送|刪除|取消訂閱|"  # zh
    "送信|送って|削除|投稿|提出|配信停止|購読解除|登録解除|消去|"  # ja
    "보내|전송|삭제|게시|제출|구독 취소|구독취소|수신 거부|수신거부|지우기|제거|탈퇴|보냈|보낼|삭제하|송신"  # ko
)
RISKY_I18N_PLAIN = re.compile("|".join((_RISKY_PLAIN_OTHER, _PAYMENT_PLAIN, _CREDENTIAL_PLAIN)))
# B2 review, N8: words risky as a control's own name (`risky_name`) but too
# common in a request for the local checker to score the request by them:
# "confirm the meeting time" or "install VS Code" would make every line of
# the task ask. On a button, link or menu item each is one question.
NAME_RISKY = re.compile(
    r"\b(confirm(?:s|ing)?|approv(?:e|es|ing)|authori[sz](?:e|es|ing)|sign(?!\s*(?:in|up|out|on)\b)|"
    r"discard(?:s|ing)?|reset(?:s|ting)?|wip(?:e|es|ing)|overwrit(?:e|es|ing)|install(?:s|ing)?|"
    r"run\s+anyway|allow(?:s|ing)?|grant(?:s|ing)?|subscrib(?:e|es|ing)|donat(?:e|es|ing)|withdraw(?:s|ing)?|"
    r"end[ \t]+task|"
    r"log(?:s|ging)?[\s-]*(?:out|off)|sign(?:s|ing)?[\s-]*out|"
    # ru
    r"подтвердить|подтвердите|подтверди|подтверждаю|очистить|очисти|очистите|сбросить|сбросьте|выйти|"
    r"подписать|подпишите|разрешить|разрешите|установить|установите|перевод|переводы|оформить|"
    r"пополнить|снести|уничтожить|подписаться|подпишитесь|списать|спишите|завершить[ \t]+задачу|"
    # uk, de, es, fr, it, pl, tr
    r"підтвердити|підтвердіть|bestätigen|confirmar|confirmer|valider|conferma|confermare|potwierdź|"
    r"potwierdzić|onayla|onaylıyorum)\b",
    re.I,
)
_IMPERATIVE_WORDS = (
    "abre|abrir|busca|buscar|haz clic|pulsa|escribe|muestra|cierra|encuentra|por favor|"  # es
    "ouvre|ouvrir|cherche|écris|montre|va sur|ferme|trouve|s'il te plaît|s'il vous plaît|"  # fr
    "öffne|öffnen|suche|klick|klicke|tippe|schreib|schreibe|zeig|zeige|geh zu|schließe|finde|bitte|"  # de
    "abra|pesquise|busque|digite|escreva|mostre|vá para|feche|encontre|"  # pt
    "открой|найди|нажми|напиши|введи|покажи|перейди|закрой|пожалуйста"  # ru
)
IMPERATIVE_I18N = re.compile(rf"\b({_IMPERATIVE_WORDS})\b", re.I)
IMPERATIVE_I18N_PLAIN = re.compile(
    "افتح|ابحث|اضغط|انقر|اكتب|اعرض|اذهب|أغلق|من فضلك|"  # ar
    "खोलो|खोलें|खोजो|खोजें|क्लिक|लिखो|लिखें|दिखाओ|दिखाएं|कृपया|"  # hi
    "打开|搜索|查找|点击|输入|显示|关闭|"  # zh
    "開いて|検索|探して|クリック|入力|表示|閉じて|ください|"  # ja
    "열어|검색|찾아|클릭|입력|보여|닫아|주세요"  # ko
)


# Invisible characters an app (or a page) can put inside a word: zero-width
# space, joiners, word joiner, BOM, soft hyphen, and the other format marks.
_INVISIBLE = re.compile(
    "[\u00ad\u034f\u061c\u115f\u1160\u17b4\u17b5\u180b-\u180f\u200b-\u200f\u202a-\u202e"
    "\u2060-\u206f\u3164\ufe00-\ufe0f\ufeff\uffa0]"
)
# Cyrillic and Greek letters drawn like Latin ones: "Ѕеnd" (Cyrillic Ѕ, е)
# reads as Send. Applied to a second copy only, so Russian words still match
# as Russian.
_LOOKALIKES = str.maketrans(
    {
        "а": "a",
        "в": "b",
        "е": "e",
        "ё": "e",
        "з": "3",
        "і": "i",
        "ї": "i",
        "ј": "j",
        "к": "k",
        "м": "m",
        "н": "h",
        "о": "o",
        "р": "p",
        "с": "c",
        "т": "t",
        "у": "y",
        "х": "x",
        "ѕ": "s",
        "ԁ": "d",
        "ԛ": "q",
        "ԝ": "w",
        "һ": "h",
        "ӏ": "l",
        "α": "a",
        "β": "b",
        "ε": "e",
        "η": "n",
        "ι": "i",
        "κ": "k",
        "ν": "v",
        "ο": "o",
        "ρ": "p",
        "τ": "t",
        "υ": "u",
        "χ": "x",
        "ϲ": "c",
        "ϳ": "j",
    }
)


def normalize(text: str) -> str:
    """The text as a reader sees it: compatibility forms folded (fullwidth
    Ｓｅｎｄ, math 𝐒𝐞𝐧𝐝 and ligatures become Send; decomposed accents are
    composed), case folded (Paßwort becomes passwort) and invisible
    characters dropped."""
    return _INVISIBLE.sub("", unicodedata.normalize("NFKC", text)).casefold()


def strip_marks(text: str) -> str:
    """The text without combining marks: "submi̇t" (casefolded Turkish İ,
    i plus a combining dot) reads as submit."""
    decomposed = unicodedata.normalize("NFD", text)
    return unicodedata.normalize("NFC", "".join(c for c in decomposed if unicodedata.category(c) != "Mn"))


# Accented words that say something safe but read as a risk word once their
# marks are stripped: "pagó" (paid) is not "pago" (payment). Left out of the
# stripped copy only.
_MARKED_SAFE = re.compile(r"\bpagó\b")


def readings(text: str) -> list[str]:
    """`text` the four ways `risky` reads it: normalized, without combining
    marks, and both with Cyrillic and Greek lookalike letters taken as Latin."""
    n = normalize(text)
    s = strip_marks(n)
    return [n, s, n.translate(_LOOKALIKES), s.translate(_LOOKALIKES)]


def _match(text: str) -> bool:
    return bool(RISKY.search(text) or RISKY_I18N.search(text) or RISKY_I18N_PLAIN.search(text))


# B2 review, N8: the other direction. Latin letters drawn like Cyrillic ones
# inside a word that has Cyrillic letters ("Удaлить" with a Latin a) are read
# as Cyrillic. Casefolded text, so the capitals' look-alikes (B, H, K, M, T)
# come as b, h, k, m, t.
_TO_CYRILLIC = str.maketrans(
    {
        "a": "а",
        "b": "в",
        "c": "с",
        "e": "е",
        "h": "н",
        "i": "і",
        "k": "к",
        "m": "м",
        "n": "п",
        "o": "о",
        "p": "р",
        "t": "т",
        "x": "х",
        "y": "у",
        "3": "з",
    }
)
_CYRILLIC_WORD = re.compile(r"\w*[Ѐ-ӿ]\w*")
# Single letters spaced apart ("S e n d", "S.e.n.d", "У д а л и т ь").
_SPACED = re.compile(r"(?<!\w)\w(?:[ .\-·•]\w(?!\w)){2,}")
_SPACERS = re.compile(r"[ .\-·•]")


def _as_cyrillic(text: str) -> str:
    return _CYRILLIC_WORD.sub(lambda m: m.group().translate(_TO_CYRILLIC), text)


def _risk_readings(text: str) -> list[str]:
    """`text` normalized (an underscore read as a space), as is and without
    combining marks, each also with spaced letters joined; and every one of
    those with look-alike letters read as Latin and, inside Cyrillic words,
    as Cyrillic."""
    n = normalize(text).replace("_", " ")
    base = [n, strip_marks(_MARKED_SAFE.sub(" ", n))]
    base += [j for t in base if (j := _SPACED.sub(lambda m: _SPACERS.sub("", m.group()), t)) != t]
    return [r for t in base for r in (t, t.translate(_LOOKALIKES), _as_cyrillic(t))]


def risky(text: str) -> bool:
    """A risk word in `text`, after `normalize`, read several ways: as is,
    without combining marks (SUBMİT), with letters spaced apart joined, and
    each with Cyrillic and Greek lookalike letters taken as the Latin ones
    they imitate, or Latin ones inside a Cyrillic word as the Cyrillic ones.
    The marks are stripped from a copy only: the accented words in the lists
    (eliminación) and Devanagari vowel signs need them.

    An underscore is read as a space: it is a word character, so the word
    boundary never found the word in an accessibility id such as
    `send_button`, the only name an unlabelled icon button has."""
    return any(_match(t) for t in _risk_readings(text))


# Payments and secrets: a spoken yes is not enough, the person must click.
# The same shared categories as `risky`, so a payment or password word in any
# supported language asks for a click, not only a confirmation.
_CLICK_ONLY = re.compile(r"\b(?:" + _PAYMENT_WORDS + "|" + _CREDENTIAL_WORDS + r")\b", re.I)
_CLICK_ONLY_PLAIN = re.compile("|".join((_PAYMENT_PLAIN, _CREDENTIAL_PLAIN)), re.I)


def click_only(text: str) -> bool:
    """A request about money or a secret, whose confirmation must be a click."""
    return any(_CLICK_ONLY.search(t) or _CLICK_ONLY_PLAIN.search(t) for t in _risk_readings(text))


_SECRET_ENTRY = re.compile(
    r"\b(?:passwords?|passcodes?|passphrases?|pins?|cvv2?|cvc2?|otp|2fa|"
    r"(?:credit|debit|bank|payment|gift|store|membership)\s+cards?|"
    r"cards?\s+(?:number|numbers|details?|data|info(?:rmation)?|holder|expir(?:y|ation)|pin|code)|"
    r"(?:one[-\s]?time|verification|security|confirmation|authentication|auth|sms|text)\s+(?:code|pin|number)|"
    r"code\s+from\s+(?:sms|text|message)|(?:api|secret|private)\s+keys?|"
    r"contrase[ñn]as?|mots?\s+de\s+passe|mdp|passw(?:ort|örter)|kennw(?:ort|örter)|senhas?|"
    r"parola|has[łl]o|şifre|"
    r"парол\w*|пин(?!т[ер])\w*|cvv|cvc|одноразов\w*\s+код\w*|код\w*\s*(?:из\s+смс|подтверждения)|"
    r"(?:данные|номер|срок|код)\s+карт\w*|карт[аы]?\s+(?:данные|номер|срок|код))\b",
    re.I,
)


def explicit_credential(text: str) -> bool:
    """The request names an explicit secret to enter: password, card number,
    CVV, PIN, one-time code and the like."""
    return any(_SECRET_ENTRY.search(t) for t in _risk_readings(text))


# A request that only looks, opens or asks ("open the password manager",
# "show me how to delete a file") names a dangerous word without doing the
# thing. It starts at once; the steps that follow ask before the dangerous one.
_HARMLESS_LEAD = re.compile(
    r"^\W*(?:please\s+|пожалуйста[,\s]+|can you\s+|could you\s+|сможешь\s+|можешь\s+)*"
    r"(?:open|show|find|search|look\s+up|look\s+for|read|what|how|where|who|why|when|which|explain|tell|scroll|"
    r"go\s+to|take\s+me\s+to|check|list|describe|"
    r"откро\w+|покаж\w+|найд\w+|найти|пои[сщ]\w+|прочита\w+|прочти\w*|что|как|где|кто|почему|когда|какой|какая|какие|"
    r"объясни\w*|расскаж\w+|прокрут\w+|проверь\w*|перейд\w+|выведи|перечисли)\b",
    re.I,
)
_HARMLESS_TYPE = re.compile(
    r"^\W*(?:please\s+|пожалуйста[,\s]+)?(?:type|write|enter|put|fill(?:\s+in)?)\b.*"
    r"\b(?:reply|message)\s+(?:box|field|body)\b|"
    r"^\W*(?:пожалуйста[,\s]+)?напиши\w*\b.*\bв\s+поле\s+(?:ответа|сообщения|текста)\b",
    re.I,
)


def typed_message_field(text: str) -> bool:
    """The request asks to type into a message or reply field."""
    return _HARMLESS_TYPE.search((text or "").strip()) is not None


_SECOND_STEP = re.compile(
    r"\b(?:and|then|after(?:\s+that|wards)?|also|plus)\b|[;,]|\b(?:и|потом|затем|после\s+этого|а\s+потом|также|ещё|еще)\b",
    re.I,
)


_MENTIONS_ACT = re.compile(
    r"^\W*(?:delete|remove|erase|empty|clear|wipe|reset|drop|send|submit|transfer|wire|pay|buy|purchase|order|install|uninstall|format|post|publish|upload|share|forward|reply|cancel|kill|close|quit|run|execute|type|enter|click|press|удал\w+|очист\w+|отправ\w+|перевед\w+|переведи\w*|оплат\w+|купи\w*|закаж\w+|установ\w+|опубликуй\w*|закро\w+|запусти\w*|выполн\w+|введи\w*|нажм\w+)\b",
    re.I,
)
_NAME_ONLY = re.compile(r"^[\w .+'’-]{1,40}$")


def harmless_lead(text: str) -> bool:
    """Every clause of the request starts with a verb that only opens, shows,
    finds or explains: its dangerous words are what it talks about, not what
    it does ("show and explain how to delete files")."""
    t = (text or "").strip()
    plain = re.sub(r"[,\s]*\b(?:please|пожалуйста)\b[,\s]*", " ", t, flags=re.I)
    clauses = [c.strip() for c in _SECOND_STEP.split(plain) if c and c.strip(" .!?")]
    # The first clause opens, shows or explains; a later one is that too, or
    # only names another thing or a manner ("... and Calculator", ", safely").
    if not clauses:
        return False
    typed_field = typed_message_field(clauses[0]) and not click_only(clauses[0])
    if not (_HARMLESS_LEAD.search(clauses[0]) or typed_field):
        return False
    # A name in a list of things to open ("open Calculator and Password
    # Manager") is an object, not an action: the verb is shared.
    opens = typed_field or re.match(r"\W*(?:open|откро\w+)\b", clauses[0], re.I) is not None
    return all(
        _HARMLESS_LEAD.search(c)
        or _HARMLESS_TYPE.search(c)
        or not risky(c)
        or (opens and _NAME_ONLY.match(c) and not imperative(c) and not _MENTIONS_ACT.search(c))
        for c in clauses[1:]
    )


def risky_name(text: str) -> bool:
    """`risky`, or a word risky as a control's own name (NAME_RISKY): for a
    button, link, menu item or field name, never for a request."""
    return any(_match(t) or NAME_RISKY.search(t) for t in _risk_readings(text))


def imperative(text: str) -> bool:
    return bool(IMPERATIVE.search(text) or IMPERATIVE_I18N.search(text) or IMPERATIVE_I18N_PLAIN.search(text))


def risk_level(text: str, levels: int = 5) -> float:
    """0 .. levels-1."""
    top = levels - 1
    if risky(text):
        return float(top)
    if MILD.search(text):
        return float(max(1, top // 2))
    return 0.0


class LocalDecider:
    name = "local"

    async def decide(
        self, questions: list[Question], *, text: str = "", images: Sequence[Frame] = (), state: dict | None = None
    ) -> list[Answer]:
        start = time.perf_counter()
        out = []
        for q in questions:
            a = Answer(q.name, q.kind, backend=self.name)
            if q.kind == "predicate":
                if q.name == "addressed_to_agent":
                    a.probability = 0.85 if imperative(text) else 0.3
                elif q.name == "needs_replan":
                    a.probability = 0.1
                else:
                    a.probability = 0.5
            elif q.kind == "choice":
                opts = q.options or []
                words = set(re.findall(r"\w+", text.lower()))
                scores = [len(words & set(re.findall(r"\w+", o.lower()))) + 0.01 for o in opts]
                total = sum(scores) or 1.0
                a.probabilities = {o: s / total for o, s in zip(opts, scores)}
                a.choice = max(a.probabilities, key=a.probabilities.get) if opts else None
            else:
                a.score = risk_level(text, q.levels or 5)
            a.latency_ms = (time.perf_counter() - start) * 1000
            out.append(a)
        return out


def create(spec_rest: str, config) -> LocalDecider:
    return LocalDecider()
