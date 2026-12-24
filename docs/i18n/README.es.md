<p align="center">
  <picture>
    <source media="(max-width: 767px)" srcset="../../docs/assets/readme/title-phone.webp">
    <img src="../../docs/assets/readme/title.webp" width="100%" alt="Heffy. Dilo y hace clic. Un agente de voz gratuito para Windows.">
  </picture>
</p>

<p align="center">
  <picture>
    <source media="(max-width: 767px)" srcset="../../docs/assets/readme/hero-phone.webp">
    <img src="../../docs/assets/readme/hero.webp" width="100%" alt="En una demostración animada, dices «Heffy, busca las facturas del mes pasado y envíaselas por correo a Anna». Heffy selecciona tres archivos, los adjunta a un correo nuevo y pregunta «¿Enviar el correo a Anna?» antes de enviarlo.">
  </picture>
</p>

<p align="center">
  <a href="https://github.com/arcticloud/heffy/releases/latest/download/Heffy-windows-x64.msi"><img src="../../docs/assets/readme/btn-get.webp" height="52" alt="Descargar para Windows"></a>
  <a href="#qué-puede-hacer"><img src="../../docs/assets/readme/btn-what.webp" height="52" alt="¿Qué puede hacer?"></a>
  <a href="#es-seguro"><img src="../../docs/assets/readme/btn-safe.webp" height="52" alt="¿Es seguro?"></a>
</p>

<p align="center">
  <strong>Dices lo que quieres, o lo escribes, y Heffy hace clic y escribe por ti en tus aplicaciones de Windows.</strong><br>
  Esta es una versión temprana de Heffy y lo estamos desarrollando de forma abierta. Si se atasca, por favor, avísanos en <a href="https://github.com/arcticloud/heffy/issues">Issues</a>.
</p>

[English](../../README.md) · [Русский](README.ru.md) · **Español** · [Português (Brasil)](README.pt-BR.md) · [Deutsch](README.de.md) · [Français](README.fr.md) · [简体中文](README.zh-CN.md) · [日本語](README.ja.md) · [한국어](README.ko.md) · [हिन्दी](README.hi.md) · [العربية](README.ar.md)

> Esta es una traducción del README en inglés. Si no coinciden, vale la versión en inglés.

## ¿Qué puede hacer?

<p align="center">
  <picture>
    <source media="(max-width: 767px)" srcset="../../docs/assets/readme/bento1-phone.webp">
    <img src="../../docs/assets/readme/bento1.webp" width="100%" alt="Di su nombre una vez y sigue hablando: «Heffy, abre Edge», luego «nueva pestaña» y después «abre Pinterest». Abre aplicaciones y sitios web por su nombre, por ejemplo, cuando dices «Heffy, abre el navegador». Pulsa el botón que le indiques, por ejemplo, «Exportar como PDF» en un cuadro de diálogo para guardar.">
  </picture>
</p>

<p align="center">
  <picture>
    <source media="(max-width: 767px)" srcset="../../docs/assets/readme/bento2-phone.webp">
    <img src="../../docs/assets/readme/bento2.webp" width="100%" alt="En el modo en segundo plano, Heffy añade un gráfico en Excel mientras sigues escribiendo en Word. Te sigue al segundo monitor. Los comandos rápidos, como «desplázate hacia abajo», funcionan en 11 idiomas y se ejecutan en tu PC sin un modelo.">
  </picture>
</p>

<p align="center">
  <picture>
    <source media="(max-width: 767px)" srcset="../../docs/assets/readme/bento3-phone.webp">
    <img src="../../docs/assets/readme/bento3.webp" width="100%" alt="Heffy funciona con modelos de OpenAI, Claude, Gemini, DeepSeek y OpenRouter, o con Ollama, LM Studio y modelos en tu propio PC. Puedes elegir uno de los nueve compañeros, o ninguno.">
  </picture>
</p>

Encontrarás más cosas que puedes pedirle en [20 ejemplos de peticiones](../../docs/guide/what-heffy-can-do.md).

## ¿Es seguro?

Heffy realiza al instante las acciones habituales, como abrir, hacer clic, desplazarse y escribir. Se detiene y te pregunta antes cuando un paso podría tener consecuencias:

- borrar, enviar o publicar,
- pagar, o escribir una contraseña o los datos de una tarjeta,
- cambiar la configuración del sistema o instalar software,
- ejecutar un comando de terminal.

A menudo puedes responder en voz alta. En los pagos y las contraseñas siempre tienes que hacer clic tú. **Pulsa Esc dos veces rápido para detener a Heffy** en cualquier momento.

Heffy puede leer mal una pantalla, así que comprueba el destinatario y los archivos adjuntos antes de confirmar un correo. Encontrarás las reglas completas y cómo comunicar un problema en privado en [SECURITY.md](../../SECURITY.md).

## ¿Qué sale de mi PC?

<p align="center">
  <picture>
    <source media="(max-width: 767px)" srcset="../../docs/assets/readme/privacy-phone.webp">
    <img src="../../docs/assets/readme/privacy.webp" width="100%" alt="Dos listas. En tu PC se quedan la detección de su nombre, tus claves de API en el Administrador de credenciales de Windows, los comandos rápidos, la configuración y los registros. Al modelo que elijas se envían tu petición, las capturas de pantalla, el texto de las aplicaciones, los nombres de los botones y, con el reconocimiento de voz en la nube, tu voz.">
  </picture>
</p>

Con un modelo en la nube, tu petición, las capturas de pantalla, el texto de las aplicaciones y los nombres de los botones se envían al proveedor que hayas elegido. Si activas la memoria, también puede incluirse un resumen de las tareas recientes. Si eliges un verificador de seguridad en la nube, este también recibe la acción propuesta y una captura de pantalla. El reconocimiento de voz en la nube envía tu audio al servicio de transcripción.

Con **Keep it on this PC** (mantenerlo en este PC), el análisis de pantalla, la voz y la planificación se quedan en tu equipo una vez descargados los modelos. Tus demás aplicaciones siguen funcionando como siempre, así que un correo que envíes seguirá llegando a su destinatario.

Si quieres que Heffy vea solo una ventana, elige **Private mode: one app** (modo privado: una aplicación). Cubre de negro los campos de contraseña que Windows le indica, aunque algunas aplicaciones no marcan los suyos. Tus claves de API se guardan en el Administrador de credenciales de Windows y los informes de fallos están desactivados hasta que tú los actives. Tienes más detalles en [Seguridad y privacidad](../../docs/guide/safety.md).

## ¿Cómo lo instalo?

Necesitas Windows 10 u 11 en un PC de 64 bits. Ejecuta esta línea en PowerShell:

```powershell
irm https://raw.githubusercontent.com/arcticloud/heffy/main/scripts/install.ps1 | iex
```

El [script](../../scripts/install.ps1) descarga el instalador más reciente, comprueba su hash SHA-256 y luego inicia Windows Installer. Python ya viene incluido. También puedes descargar [Heffy-windows-x64.msi](https://github.com/arcticloud/heffy/releases/latest/download/Heffy-windows-x64.msi) por tu cuenta.

<details>
<summary>Comprobar el MSI manualmente</summary>

Descarga [SHA256SUMS](https://github.com/arcticloud/heffy/releases/latest/download/SHA256SUMS) en la misma carpeta que el MSI y ejecuta esto desde ahí. Abre el MSI solo si la comprobación muestra `OK`.

```powershell
$f = "Heffy-windows-x64.msi"
$line = @(Select-String -LiteralPath .\SHA256SUMS -SimpleMatch "  $f")
$hash = if (Test-Path -LiteralPath $f) { (Get-FileHash -LiteralPath $f -Algorithm SHA256).Hash }
if ($hash -and $line.Count -eq 1 -and $line[0].Line.Split(" ")[0] -eq $hash) { "OK: matches SHA256SUMS" } else { "STOP: does not match, do not run it" }
```

El MSI todavía no está firmado, así que es posible que SmartScreen muestre un aviso sobre un editor desconocido. Si el hash coincide, elige **More info** («Más información») y luego **Run anyway** («Ejecutar de todas formas»).

También puedes consultar con la CLI de GitHub qué flujo de trabajo generó el archivo:

```powershell
gh attestation verify Heffy-windows-x64.msi --repo arcticloud/heffy --signer-workflow arcticloud/heffy/.github/workflows/release.yml
```

</details>

Heffy también tiene una [aplicación independiente para macOS](../../app/) y una [versión preliminar del cliente para Linux](../../clients/README.md#linux-client).

### Pruébalo en un minuto

Durante la configuración eliges un modelo, seleccionas **Do it for me** (hazlo por mí) y activas la detección de su nombre. Después prueba esto:

1. Di **«Heffy, abre el bloc de notas»**. El Bloc de notas se abre sin que hagas clic.
2. Haz clic en la nota en blanco, mantén pulsado **Ctrl+Espacio**, di **«escribe hola»** y suelta. Aparece la palabra.
3. Mantén pulsadas las mismas teclas y di **«deshacer»**, y la palabra desaparece.

También puedes escribir una petición en el panel de Heffy. La [guía de inicio](../../docs/guide/getting-started.md) explica el resto, y [Solución de problemas](../../docs/guide/troubleshooting.md) te ayuda cuando algo sale mal.

## Cómo funciona por dentro

La aplicación de Windows está escrita en Rust e inicia un proceso de Python en tu PC. Ese proceso planifica cada paso con el modelo que hayas elegido y lo comprueba antes de que la aplicación haga clic o escriba. También puedes configurar Heffy desde tu agente de programación mediante su [CLI y servidor MCP](../../skills/heffy/SKILL.md).

<details>
<summary>Cómo se conectan las partes y cómo se comprueban las actualizaciones</summary>

```mermaid
flowchart TD
  W[Windows app] --> C[Rust client core]
  C <--> B[Local Python brain]
  C <--> I[Windows capture and input]
  L[Rust CLI clients] <--> B
  B <--> M[Local models]
  B <-->|If selected| P[Cloud model and speech providers]
```

Los dos procesos se comunican mediante un WebSocket local en `/v1/session`. Heffy busca actualizaciones una vez al día si dejas activada esa opción. Antes de instalar una, verifica un manifiesto firmado, la versión y el hash SHA-256 de la descarga. Si una actualización no supera alguna comprobación, no se instala. Los detalles están en [publicación de actualizaciones](../../docs/releasing-updates.md).

[Aplicación de Windows](../../clients/windows-app/README.md) · [Clientes en Rust](../../clients/README.md) · [Cerebro en Python](../../src/heffy/) · [Protocolo](../../protocol/)

</details>

## Compílalo desde el código fuente

En Windows x64, instala Python 3.13, Rust con la cadena de herramientas MSVC, Visual Studio C++ Build Tools y el Windows SDK. Usa una carpeta con una ruta corta y ejecuta:

```powershell
git clone https://github.com/arcticloud/heffy.git
cd heffy
python -m venv .venv
.\.venv\Scripts\Activate.ps1
python -m pip install -e ".[local-stt]"
$env:CARGO_TARGET_DIR = Join-Path $PWD "target"
cargo build --locked --manifest-path clients/Cargo.toml -p heffy-app
.\target\debug\heffy.exe
```

En [Compilar el MSI](../../clients/windows/README.md) se explica cómo crear el instalador. Para enviar una corrección o una idea, empieza por [CONTRIBUTING.md](../../CONTRIBUTING.md).

## ¿Quieres ayudar a que Heffy crezca?

**Heffy es gratuito y de código abierto, y queremos que siga siéndolo.** Si tu empresa quiere apoyar el proyecto, construir algo con él o necesita una versión para su propio equipo, nos encantará conversar.

<p align="center">
  <a href="https://go.cloudroom.dev/ua5012bd06" rel="sponsored noopener"><picture><source media="(max-width: 600px)" srcset="../../docs/assets/readme/partners/cloudroom-narrow.webp" width="270"><img src="../../docs/assets/readme/partners/cloudroom.webp" width="99%" alt="Creado con Cloudroom: los agentes que escriben el código de Heffy corren en Cloudroom, con agentes en la nube de código abierto, cualquier modelo, cualquier entorno de ejecución y cualquier suscripción. Prueba Cloudroom."></picture></a>
</p>

<p align="center">
  <a href="mailto:nikpopovai@proton.me"><picture><source media="(max-width: 600px)" srcset="../../docs/assets/readme/partners/your-logo-narrow.webp" width="270"><img src="../../docs/assets/readme/partners/your-logo.webp" width="99%" alt="Tu logotipo aquí: este espacio está libre. Apoya el proyecto y tu logotipo aparecerá justo aquí en la página. Escríbenos."></picture></a>
</p>

### También del creador de Heffy

<p align="center">
  <a href="https://nikpopov.com"><picture><source media="(max-width: 600px)" srcset="../../docs/assets/readme/partners/nik-popov-narrow.webp" width="270"><img src="../../docs/assets/readme/partners/nik-popov.webp" width="49%" alt="Creado por Nik Popov (@nikpopov.ai), desarrollador de Heffy y otras herramientas de IA. Visita nikpopov.com."></picture></a>
  <a href="https://www.skool.com/gridme-ai-animation-2d-3d-2127"><picture><source media="(max-width: 600px)" srcset="../../docs/assets/readme/partners/gridme-club-narrow.webp" width="270"><img src="../../docs/assets/readme/partners/gridme-club.webp" width="49%" alt="GridMe en Skool: videos animados con IA y más de 90 estilos listos para Claude, ChatGPT y Gemini. Gratis durante 7 días y luego $39 al mes. Únete a GridMe."></picture></a>
</p>

### Lo nuevo del creador

<p align="center">
  <a href="https://nikpopov.com/editing"><picture><source media="(max-width: 600px)" srcset="../../docs/assets/readme/partners/gridme-edit.webp" width="270"><img src="../../docs/assets/readme/partners/gridme-edit.webp" width="32.5%" alt="GridMe Edit, $87: te grabas frente a la cámara y tu agente de IA edita el video. Obtén GridMe Edit."></picture></a>
  <a href="https://nikpopov.com/ai-double"><picture><source media="(max-width: 600px)" srcset="../../docs/assets/readme/partners/ai-double.webp" width="270"><img src="../../docs/assets/readme/partners/ai-double.webp" width="32.5%" alt="Tu doble de IA, $67: te grabas una sola vez y después tu doble dice todo lo que escribas. Ver el doble de IA."></picture></a>
  <a href="https://dmtrigger.app"><picture><source media="(max-width: 600px)" srcset="../../docs/assets/readme/partners/dm-trigger.webp" width="270"><img src="../../docs/assets/readme/partners/dm-trigger.webp" width="32.5%" alt="DM Trigger, gratis: una alternativa de código abierto a ManyChat para Instagram que corre en tu propio servidor. Abrir DM Trigger."></picture></a>
</p>

<p align="center">
  <a href="https://nikpopov.com/3d"><picture><source media="(max-width: 600px)" srcset="../../docs/assets/readme/partners/gridme-3d-narrow.webp" width="270"><img src="../../docs/assets/readme/partners/gridme-3d.webp" width="49%" alt="GridMe 3D, $147: enséñale a tu agente de IA a crear videos en 3D con Blender. Obtén GridMe 3D."></picture></a>
  <a href="https://nikpopov.com/content-factory"><picture><source media="(max-width: 600px)" srcset="../../docs/assets/readme/partners/content-factory-narrow.webp" width="270"><img src="../../docs/assets/readme/partners/content-factory.webp" width="49%" alt="Content Factory, $297: busca ideas, escribe guiones, crea Reels y los publica. Ver Content Factory."></picture></a>
</p>

<p align="center">
  <picture><source media="(max-width: 600px)" srcset="../../docs/assets/readme/partners/waitlist-narrow.webp" width="270"><img src="../../docs/assets/readme/partners/waitlist.webp" width="99%" alt="Un curso de vibe coding está en camino y llegará pronto. Al inscribirte en la lista de espera, recibes de regalo un paquete de habilidades de seguridad."></picture>
</p>

**Construyamos algo juntos.** Si Heffy debería saber usar tu aplicación o servicio, podemos hacer que funcionen juntos.

**Una versión para tu equipo.** Si tu equipo trabaja con sus propias aplicaciones y reglas, podemos adaptar Heffy para que encaje con ellas.

Para patrocinios, colaboraciones y proyectos a medida: [nikpopovai@proton.me](mailto:nikpopovai@proton.me)

Si Heffy te resulta útil, también puedes [patrocinarlo en GitHub](https://github.com/sponsors/arcticloud).

Gracias a [Walid Boulanouar](https://github.com/walidboulanouar) y a los colaboradores que crearon el proyecto original.

## Licencia

[MIT](../../LICENSE) · [Avisos de terceros](../../clients/windows/packaging/THIRD-PARTY-NOTICES.txt)
