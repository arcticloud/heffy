# Heffy

[English](../../README.md) · [Русский](README.ru.md) · **Español** · [Português (Brasil)](README.pt-BR.md) · [Deutsch](README.de.md) · [Français](README.fr.md) · [简体中文](README.zh-CN.md) · [日本語](README.ja.md) · [한국어](README.ko.md) · [हिन्दी](README.hi.md) · [العربية](README.ar.md)

> Esta es una traducción del README en inglés. Si no coinciden, vale la versión en inglés.

Heffy es un asistente de voz y pantalla para Windows, con soporte para macOS en camino. Mantienes pulsado Ctrl+Space, dices lo que quieres hacer y Heffy lo hace de verdad en tu pantalla: encuentra el botón, hace clic, escribe el texto y desplaza la página. Una petición normal se ejecuta al momento. Heffy pregunta solo antes de algo de verdad peligroso: borrar, enviar o publicar, pagar, introducir una contraseña o datos de tarjeta, cambiar ajustes del sistema, instalar software o ejecutar un comando en la terminal. Pagar y las contraseñas necesitan tu propio clic físico; las demás preguntas se pueden responder con la voz.

Es gratuito y de código abierto, con licencia MIT. Puedes leer más sobre él en [heffy.dev](https://heffy.dev).

![Heffy — you talk, and Heffy does the clicking](../../docs/assets/heffy-product.png)

![Heffy encuentra las facturas del mes pasado y pregunta antes de enviárselas a Anna](../../docs/assets/heffy-demo.gif)

## Para quién es

Heffy es para quienes pasan el día en aplicaciones de Windows y prefieren decir "abre mi última factura y envíasela a Anna" antes que ir haciendo clic por cinco ventanas para conseguirlo. También ayuda cuando tienes las manos ocupadas, cuando te cuesta usar el mouse o cuando simplemente no sabes dónde está un ajuste y quieres que alguien te lo enseñe. Si eliges el modo Guide, no actúa nunca: señala el lugar correcto de la pantalla y te lo explica, y los clics los haces tú.

## Instalación

Necesitas Windows 10 u 11 en un PC de 64 bits.

Heffy funciona en Windows y macOS. Windows está admitido. macOS está admitido y aún está en desarrollo. Linux no está admitido: el código sigue en el repositorio, pero no hay compilaciones para Linux ni correcciones para Linux.

**La forma fácil: pídeselo a tu agente de código.** Pega esto en Claude Code, Codex, Cursor u OpenCode:

```text
Read https://raw.githubusercontent.com/arcticloud/heffy/main/skills/heffy/SKILL.md and set up Heffy for me. Install it, run `heffy-cli doctor --json`, and add the `heffy` entry from `heffy-cli mcp --print-config` to your MCP config without changing any other entry.
```

También puedes añadir la skill con `npx skills add arcticloud/heffy`. El agente te pregunta antes de instalar nada. Luego abres Heffy, eliges un modelo, pegas su clave y aceptas lo que Heffy comparte; a partir de ahí el agente puede pedirle a Heffy que trabaje en tu pantalla. No puede responder a las preguntas de Heffy por ti ni desactivar ninguno de sus ajustes de seguridad.

**A mano.** Ejecuta esto en PowerShell:

```powershell
irm https://raw.githubusercontent.com/arcticloud/heffy/main/scripts/install.ps1 | iex
```

El script descarga el instalador de la última versión, lo comprueba contra el `SHA256SUMS` de esa versión y solo entonces inicia el instalador normal de Windows. Si el archivo no coincide, lo borra y no instala nada.

O hazlo tú mismo: descarga `Heffy-windows-x64.msi` desde la [página de versiones](https://github.com/arcticloud/heffy/releases) y ejecútalo. El instalador lo trae todo, incluido el Python con el que funciona el cerebro de Heffy, así que no tienes que instalar nada más.

El instalador todavía no está firmado, así que Windows SmartScreen te avisará antes de ejecutarlo. Antes de elegir **More info** (Más información) y luego **Run anyway** (Ejecutar de todas formas), comprueba que el archivo es el que generó nuestra versión. Descarga `SHA256SUMS` de esa misma versión en la misma carpeta y ejecuta esto en PowerShell dentro de esa carpeta:

```powershell
$f = "Heffy-windows-x64.msi"   # the file you downloaded
$line = @(Select-String -LiteralPath .\SHA256SUMS -SimpleMatch "  $f")
$hash = if (Test-Path -LiteralPath $f) { (Get-FileHash -LiteralPath $f -Algorithm SHA256).Hash }
if ($hash -and $line.Count -eq 1 -and $line[0].Line.Split(" ")[0] -eq $hash) { "OK: matches SHA256SUMS" } else { "STOP: does not match, do not run it" }
```

Los dos archivos vienen de la misma página, así que esto detecta una descarga dañada o sustituida, pero no una página de versiones que controle otra persona. Si tienes GitHub CLI, `gh attestation verify Heffy-windows-x64.msi --repo arcticloud/heffy --signer-workflow arcticloud/heffy/.github/workflows/release.yml` comprueba además que el archivo lo generó la propia compilación de GitHub de este repositorio. Ejecuta el instalador solo cuando la comprobación diga OK.

Heffy se instala para todos los usuarios en `Program Files\Heffy` y añade **Heffy** al menú Inicio. La primera vez que lo abres, te pide que elijas un modelo, pegues su clave y leas qué va a enviar y a quién. La configuración también te pide una vez tu visto bueno para que Heffy pueda trabajar en toda tu pantalla. Después de aceptar, empieza a mirar tu pantalla y, a partir de ahí, una petición normal se ejecuta al momento y de verdad.

Al actualizar o desinstalar, el instalador intenta cerrar el Heffy instalado en su propia sesión de Windows. Si Heffy sigue abierto, puede que Windows te pida que lo cierres.

Heffy busca una versión nueva en GitHub cuando pulsas Check now en Settings > About o Check for updates en el menú de la bandeja, y una vez al día si lo dejas activado. Solo descarga una versión firmada con la clave de actualización propia de Heffy y la instala cuando cierras Heffy o pulsas Restart, así que nunca se reinicia solo. También puedes instalar una versión nueva desde la página de versiones encima de la anterior, y tus ajustes y claves se conservan.

## Qué puede hacer

- **Háblale.** Mantén pulsado Ctrl+Space, di lo que hay que hacer y suelta. Si tu método de entrada de chino, japonés o coreano ya usa Ctrl+Space, Heffy elige Ctrl+Shift+Space la primera vez que arranca. Puedes cambiar los dos atajos en Settings (Configuración). Alt+Shift+Space abre el panel, donde también puedes escribir la petición en lugar de decirla.
- **Llámalo por su nombre.** Di "Heffy, abre el navegador". En una instalación nueva, la casilla de la palabra de activación viene marcada en el paso de voz de la primera configuración; puedes desmarcarla ahí o desactivarla más tarde en Settings > Voice. Nada escucha hasta que terminas ese paso, y nada escucha mientras no haya un cerebro conectado. Mientras escucha, el icono de la bandeja muestra un punto rojo y un pequeño detector en tu PC espera el nombre, así que nada sale del equipo antes de que lo digas. "Heffy, stop" siempre lo detiene.
- **Mira lo que está haciendo.** Un pequeño acompañante en la pantalla (un avión de papel, una flecha de papel o ninguno, como prefieras) muestra si Heffy está escuchando, pensando o trabajando, y señala el punto donde va a hacer clic. Cuando un paso necesita tu visto bueno, te lo pregunta ahí mismo. Pagar y las contraseñas necesitan tu propio clic físico, y las demás preguntas se pueden responder con la voz.
- **Elige cuánto puede hacer.** En una instalación nueva, la configuración te pide una vez tu visto bueno para que Heffy actúe en toda la pantalla (Drive, que aparece como **Do it for me**). Tras ese único consentimiento, Heffy usa tu ratón y teclado de verdad por defecto y solo pregunta antes de algo peligroso: borrar, enviar o publicar, pagar, contraseñas y datos de tarjeta, ajustes del sistema, instalar, ejecutar un comando en la terminal. En Settings también puedes elegir Background (dentro de una aplicación que elijas mientras sigues usando el resto del PC), Dry-run (muestra dónde haría clic y no toca nada) o Guide (explica y señala, y nunca actúa).
- **Usa el modelo que prefieras.** El primer paso de la configuración conecta un cerebro, y Heffy comprueba que responde antes de seguir. Puede ser el plan de ChatGPT que ya pagas, con la sesión iniciada en la aplicación Codex; o OpenRouter, OpenAI, Anthropic, Google Gemini, DeepSeek, Groq o tu propio servidor compatible con OpenAI, con tu propia clave; o un modelo que se ejecute en tu PC con Ollama o LM Studio, que no necesita ninguna clave.
- **Elige adónde va tu voz.** En Settings > Voice puedes descargar una sola vez un modelo de reconocimiento de voz (Parakeet, GigaAM para ruso, Canary o Whisper), y a partir de ahí tu voz se convierte en texto en este mismo equipo, sin internet. También puedes usar Groq, AssemblyAI, Deepgram, Gemini u OpenAI con tu clave, o tu propio servidor de voz. Si el cerebro es DeepSeek y no tienes otra clave de voz, DeepSeek convierte tu voz en texto con la clave del cerebro.
- **Mantenlo en este PC.** En Settings > Models, «Keep it on this PC» descarga un pequeño modelo de visión (Qwen3-VL 2B) y uno de voz, unos 2,2 GB en total, y los ejecuta en tu propio ordenador, así que las capturas de pantalla, tu voz y tus peticiones no salen nunca de él y funciona sin internet. Heffy comprueba los archivos del modelo contra hashes SHA-256 fijos en cada inicio y solo cambia a él después de que el modelo haya encontrado el botón Save en una captura de ejemplo. Con esta opción Heffy no pide ninguna clave y no ofrece voz en la nube ni modo Live.
- **Los comandos simples funcionan sin modelo.** «Scroll down», «next tab», «zoom in», «click», «press Ctrl+C», «type ...», «open Notepad», «take a screenshot» (va a tu portapapeles) y «label ...» (una nota junto al puntero) se reconocen en tu PC, en inglés y otros diez idiomas, y pasan por las mismas comprobaciones de seguridad que todo lo demás, sin modelo y sin espera. Di o escribe «what can I say» para verlos. Después de unos cuantos, escribe «save last 2 as search» en el panel para guardarlos como rutina y ejecútala más tarde con «run search».
- **Escucha la respuesta.** Las respuestas aparecen en pantalla. Si activas las respuestas habladas, Heffy además las lee en voz alta con una voz de Windows, y si pulsas el atajo para hablar o Esc, se calla.
- **Revisa lo que pasó.** History muestra lo que pediste y lo que hizo Heffy. Guarda cuántos caracteres escribió, pero nunca el texto en sí.

## Cómo te protege

- **Solo pregunta antes de lo que no se puede deshacer.** Borrar, enviar o publicar, pagar, introducir una contraseña o datos de tarjeta, cambiar ajustes del sistema, instalar software y ejecutar un comando en la terminal esperan tu Sí. Pagar y las contraseñas siempre necesitan tu propio clic físico; las demás preguntas se pueden responder con la voz. Algunos pasos preguntan siempre, aunque desactives las confirmaciones: los atajos que cierran una aplicación, una ventana o una pestaña (Alt+F4, Ctrl+W, Ctrl+F4, Ctrl+Q), cualquier cosa que se escriba en una terminal, en el cuadro Ejecutar o en el Administrador de tareas, y abrir un programa o un archivo de script.
- **Siempre puedes detenerlo.** Pulsa Esc dos veces y todo se detiene. En Drive y en Dry-run, también se detiene si tocas el mouse o el teclado.
- **Las contraseñas quedan fuera.** Heffy nunca lee lo que hay en un campo de contraseña. Antes de enviar cada captura de pantalla, revisa la pantalla con Windows UI Automation y pinta de negro los campos de contraseña. Si no puede saber dónde está uno de esos campos, directamente no envía esa captura. Vuelve a revisar la ventana activa cada segundo y las demás ventanas cada 5 segundos, así que un campo que aparezca entre dos revisiones puede verse hasta la siguiente, y los campos que una aplicación no comunica a UI Automation no quedan cubiertos. Si la conexión se corta mientras hablas, Heffy te pide que repitas la petición.
- **No se toca a sí mismo.** Heffy nunca hace clic ni escribe en sus propias ventanas, y sus ventanas quedan fuera de las capturas salvo que lo permitas en Settings. Mientras una tarea está en marcha, nadie puede cambiar los ajustes que hacen a Heffy menos cuidadoso, ni siquiera el propio agente. Primero detén la tarea y luego cámbialos.
- **Tus claves se quedan en Windows.** Las claves de los proveedores se guardan en el Credential Manager de Windows (Administrador de credenciales) y solo van al cerebro que inicia Heffy. Nunca se escriben en archivos ni en registros. Ten en cuenta que Credential Manager las protege de otros usuarios de Windows, pero no de otros programas que ejecutes con tu propia cuenta.
- **Sin telemetría.** Heffy no nos envía nada. Tu pantalla, tu voz y el texto de la aplicación que estás usando van solo a los proveedores de modelos que elegiste, y si el modelo y el reconocimiento de voz funcionan en tu propio PC, no sale nada del equipo.

Esto es lo que se envía y a quién:

| Qué | Cuándo | A quién |
|---|---|---|
| Una captura de tu pantalla (o de una sola aplicación en Background) | Cada vez que el modelo planifica el siguiente paso | El modelo que elegiste |
| Tu voz | Mientras mantienes pulsado el atajo para hablar, o después de decir el nombre | Tu proveedor de voz a texto (OpenAI por defecto), o nadie si usas un modelo de voz en este PC |
| Los nombres de los botones y campos de la aplicación en la que trabaja | Cada vez que el modelo planifica el siguiente paso | El modelo que elegiste |

Si encuentras un problema de seguridad, avísanos en privado como se explica en [SECURITY.md](../../SECURITY.md).

## Dónde guarda Heffy sus cosas

Los ajustes están en `%APPDATA%\Heffy`. El historial, las notas del asistente sobre tus aplicaciones (se guardan 30 días) y los registros están en `%LOCALAPPDATA%\Heffy`. El cerebro guarda sus datos y los modelos de voz descargados en `%USERPROFILE%\.heffy`. Las claves están en Credential Manager, bajo `dev.heffy.app`.

Al desinstalar se eliminan el programa, la entrada del menú Inicio y la opción **Open Heffy when I sign in**. Tus ajustes, tu historial y tus claves se quedan, por si vuelves a instalar Heffy. Si también quieres borrarlos, elimina las carpetas de arriba y las entradas que empiezan por `dev.heffy.app/` en Control Panel > Credential Manager > Windows Credentials (Panel de control > Administrador de credenciales > Credenciales de Windows).

## Desde la línea de comandos

El instalador también añade dos comandos al PATH. `heffy-brain.cmd` inicia un cerebro en tu propio equipo, y `heffy-cli` le envía una petición. El cerebro que va dentro de la aplicación solo acepta conexiones de la propia aplicación, así que para la línea de comandos inicia uno aparte:

```powershell
heffy-brain.cmd --port 8799
heffy-cli --brain ws://127.0.0.1:8799/v1/session --text "open Notepad"
```

`heffy-cli` funciona en Dry-run salvo que pidas otro modo. Las opciones están en [`clients/windows/README.md`](../../clients/windows/README.md). La aplicación de escritorio, en cambio, actúa por defecto en toda la pantalla después del único visto bueno de la configuración.

## Cómo está montado

![Arquitectura de Heffy: la aplicación de Windows, el cerebro local incluido y los clientes en Rust](../../docs/assets/drawn/architecture.webp)

La aplicación de Windows (`heffy.exe`) ejecuta un cerebro Python incluido en loopback y habla con él mediante un protocolo WebSocket. El cliente en Rust captura la pantalla, lee UI Automation y ejecuta los pasos; el cerebro planifica, aplica la barrera de seguridad y habla con los proveedores de modelos y voz que elijas. A nosotros no se nos envía nada.

[ARCHITECTURE.md](../../ARCHITECTURE.md) tiene los diagramas de componentes, del flujo de seguridad y de instalación y actualización, tanto renderizados como en código Mermaid. Para las tripas de la aplicación consulta [`clients/windows-app/README.md`](../../clients/windows-app/README.md) y para el instalador [`clients/windows/README.md`](../../clients/windows/README.md).

## Compilarlo tú mismo

Necesitas Windows 10 u 11 x64, [Rust](https://rustup.rs) con la toolchain de MSVC, el Windows SDK (aporta `rc.exe`, que mete el icono en el exe) y Python 3.13. El reconocimiento de voz en tu PC y la palabra de activación necesitan Python 3.12 o 3.13, así que 3.13 es la opción segura. Para compilar el instalador también necesitas PowerShell 7.

Pon la salida de Cargo en una carpeta con una ruta corta, porque un checkout en una ruta muy profunda choca con el límite de 260 caracteres de Windows:

```powershell
git clone https://github.com/arcticloud/heffy
cd heffy
python -m venv .venv
.venv\Scripts\Activate.ps1
pip install -e ".[local-stt]"          # the brain, which the app starts from this environment
$env:CARGO_TARGET_DIR = "C:\ft"
cargo build --locked --manifest-path clients/Cargo.toml -p heffy-app
C:\ft\debug\heffy.exe
```

Para compilar el instalador, ejecuta `pwsh clients/windows/packaging/build-msi.ps1 -HostPython python`. Genera el archivo y nada más: no firma, no sube ni publica nada.

Las pruebas funcionan sin conexión. Usan un modelo falso y nunca tocan tu mouse, tu teclado ni tus ajustes reales:

```powershell
pip install -e ".[dev]"
pytest
cargo test --locked --manifest-path clients/Cargo.toml -p heffy-app -p heffy-windows
```

Cómo está montada la aplicación se explica en [`clients/windows-app/README.md`](../../clients/windows-app/README.md), y cómo se compila el instalador, en [`clients/windows/README.md`](../../clients/windows/README.md). Lee [CONTRIBUTING.md](../../CONTRIBUTING.md) antes de enviar un pull request.

## Patrocinadores y socios

Heffy es gratuito y de código abierto. Si te resulta útil, puedes patrocinar su desarrollo en GitHub Sponsors: https://github.com/sponsors/arcticloud. Heffy está abierto a patrocinadores y socios: escribe a nikpopovai@proton.me.

## Licencia

MIT, consulta [LICENSE](../../LICENSE). Las licencias de todo lo que incluye el instalador están en [THIRD-PARTY-NOTICES.txt](../../clients/windows/packaging/THIRD-PARTY-NOTICES.txt), y la aplicación abre ese mismo archivo desde About > Open-source licences.
