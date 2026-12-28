# Instalar GridFlow

Read in English: [../INSTALLING.md](../INSTALLING.md)

Cómo instalar la app en tu computadora. Para compartir los libros con otras personas por medio de un servidor, alguien tiene que seguir además la [guía del servidor](DESPLIEGUE.md); los demás solo instalan la app.

- [Qué archivo](#qué-archivo)
- [Windows](#windows)
- [Mac](#mac)
- [Linux: AppImage](#linux-appimage)
- [Ubuntu y Debian](#ubuntu-y-debian)
- [Arch Linux](#arch-linux)
- [Revisar el archivo que descargaste](#revisar-el-archivo-que-descargaste)
- [El primer arranque](#el-primer-arranque)
- [Tus datos](#tus-datos)
- [Actualizar](#actualizar)
- [Quitar GridFlow](#quitar-gridflow)
- [Nadie puede iniciar sesión](#nadie-puede-iniciar-sesión)

## Qué archivo

Descárgalo solo de las [versiones del proyecto](https://github.com/DanielS0720/GridFlow/releases/latest), en la parte **Assets**. En los nombres, `<versión>` es un número como `0.3.0`.

| Sistema | Archivo |
|---|---|
| Windows 10 u 11, de 64 bits, Intel o AMD | `GridFlow-<versión>-win-x64.msi` |
| Mac con Apple Silicon (M1 o posterior), macOS 11 o posterior | `GridFlow-<versión>-macos-arm64.dmg` |
| Mac con procesador Intel, macOS 11 o posterior | `GridFlow-<versión>-macos-x64.dmg` |
| Ubuntu 22.04, Debian 12 o posteriores, Intel o AMD | `gridflow_<versión>_amd64.deb` |
| Cualquier otro Linux reciente, Intel o AMD | `GridFlow-<versión>-linux-x64.AppImage` |

Para saber qué Mac tienes, abre el menú Apple → **Acerca de esta Mac**: dice **Chip** (Apple Silicon) o **Procesador** (Intel). No hay app para Linux en ARM.

Los demás archivos no son para instalar a mano. Los `.nupkg`, `.json` y `.minisig` son los que la app descarga para actualizarse, `gridflow-api-…` es el servidor, `gridflow-bin-…` es la receta para Arch, y `libfuse-…` y `appimage-type2-runtime-…` son código fuente de una parte de la AppImage.

GridFlow es gratis y no le paga a Microsoft ni a Apple para que lo firmen. Por eso Windows y macOS te avisan la primera vez que no saben quién lo hizo. Los pasos de abajo dicen cómo seguir. Hazlo solo con un archivo de la dirección de arriba.

## Windows

1. Abre el archivo `.msi`.
2. Si una ventana azul dice **Windows protegió su PC**, presiona **Más información** y después **Ejecutar de todas formas**.
3. Sigue el instalador. No pide carpeta ni contraseña de administrador: instala GridFlow solo para tu usuario.
4. Al final, deja marcada la casilla que inicia GridFlow. Después lo encuentras en el menú Inicio como **GridFlow App**.

Si no aparece **Ejecutar de todas formas**, puede que Windows 11 tenga activado el **Control inteligente de aplicaciones** (Smart App Control). Bloquea los programas sin firma, y Microsoft no da manera de permitir uno solo. Se puede desactivar en la app Seguridad de Windows, en la parte de control de aplicaciones y navegador, pero eso le quita una protección a toda la computadora: decídelo con quien la cuida. En una computadora de una empresa, el administrador también puede haber bloqueado estos programas.

## Mac

1. Abre el archivo `.dmg` y arrastra **GridFlow** a **Applications** (Aplicaciones).
2. Abre GridFlow desde Aplicaciones. macOS dice que no puede comprobarlo y no lo abre. Cierra el aviso, pero no con el botón de mover a la basura.
3. Abre **Configuración del Sistema → Privacidad y seguridad**, baja hasta el mensaje sobre GridFlow y presiona **Abrir de todos modos**. El botón está ahí más o menos una hora después de que intentaste abrir la app; si no está, intenta abrirla otra vez.
4. Confirma con **Abrir** y escribe la contraseña de tu Mac.

Solo hace falta una vez. Copia siempre la app a Aplicaciones: desde dentro del `.dmg` no puede actualizarse.

## Linux: AppImage

Un solo archivo que funciona en casi todas las distribuciones y se actualiza solo. Ponlo en una carpeta tuya, con un nombre sin la versión, porque una actualización reemplaza el archivo y conserva su nombre. Si tu carpeta de descargas se llama de otra manera, cambia `Descargas`:

```sh
mkdir -p ~/Applications
mv ~/Descargas/GridFlow-*-linux-x64.AppImage ~/Applications/GridFlow.AppImage
chmod +x ~/Applications/GridFlow.AppImage
~/Applications/GridFlow.AppImage
```

No agrega nada al menú de aplicaciones. Si dice que no encuentra `fusermount` o FUSE, instala el paquete `fuse3` de tu distribución, o arráncalo con `--appimage-extract-and-run` al final de la última línea.

Se probó en Fedora y Debian 12.

## Ubuntu y Debian

En la carpeta del archivo que descargaste:

```sh
sudo apt install ./gridflow_*_amd64.deb
```

El `./` es necesario. Después GridFlow está en el menú de aplicaciones, y en la terminal como `gridflow`. Este paquete no se actualiza solo: consulta [Actualizar](#actualizar). Se probó en Ubuntu 22.04 y 24.04 y en Debian 12.

## Arch Linux

Cada versión trae la receta del paquete `gridflow-bin`, que instala el mismo programa que el `.deb`. Si ya está en el AUR, úsalo como acostumbras. Si todavía no está, haz el paquete con el archivo `gridflow-bin-<versión>.PKGBUILD` de la versión, en una carpeta vacía:

```sh
mv gridflow-bin-*.PKGBUILD PKGBUILD
makepkg -si
```

La receta se probó en Arch.

## Revisar el archivo que descargaste

Es opcional, y dice si la descarga se dañó. Descarga `SHA256SUMS` de la misma versión en la misma carpeta, y abre ahí una terminal.

En Windows, en PowerShell. Debe responder `True`; cambia el nombre por el de tu archivo:

```powershell
$file = 'GridFlow-0.3.0-win-x64.msi'
(Select-String -Path SHA256SUMS -SimpleMatch $file).Line.Split(' ')[0] -eq (Get-FileHash $file).Hash
```

En una Mac:

```sh
shasum -a 256 --ignore-missing -c SHA256SUMS
```

En Linux:

```sh
sha256sum --ignore-missing -c SHA256SUMS
```

La línea de tu archivo debe terminar en `OK` (o `La suma coincide`). Si no, borra el archivo y descárgalo otra vez. Esto no demuestra quién hizo el archivo: quien pudiera cambiarlo en esa página también podría cambiar la lista. Las actualizaciones que la app descarga sola sí llevan una firma, y la app siempre la revisa.

## El primer arranque

GridFlow pregunta dónde están los libros:

- **En esta computadora:** presiona **Usar esta computadora** y crea el negocio con su nombre, tu usuario y tu contraseña. No necesita internet ni una cuenta en ningún lado.
- **En un servidor:** escribe la dirección que te dieron, como `https://gridflow.example.com`, presiona **Conectar** e inicia sesión con tu usuario.

**Guarda bien tu contraseña.** Ningún correo la puede recuperar. En un negocio con varios dueños, uno le puede poner una contraseña nueva a otro; es buena idea que haya dos.

**Haz respaldos.** En esta computadora, los libros están en un solo archivo, y si el disco se descompone se pierden. Un dueño hace una copia con **Configuración → Respaldo y sesiones → Hacer un respaldo…**: guárdala en otro disco o en la nube. La copia tiene todos tus registros, así que trátala como algo privado.

## Tus datos

El programa y tus datos están en lugares distintos: actualizar o quitar el programa no toca los datos.

| | Libros y registro de la app | Preferencias |
|---|---|---|
| Windows | `%LOCALAPPDATA%\GridFlow\data\` | `%LOCALAPPDATA%\GridFlow\config\` |
| Mac | `~/Library/Application Support/GridFlow/` | la misma carpeta |
| Linux | `~/.local/share/gridflow/` | `~/.config/gridflow/` |

- `gridflow.db` tiene los libros, cuando están en esta computadora. Mientras GridFlow está abierto puede haber junto a él archivos que empiezan igual: no los borres ni los copies a mano; usa **Hacer un respaldo…**.
- `gridflow.db.backup-v…` es una copia que GridFlow hace solo antes de que una versión nueva cambie el archivo. No se borran; puedes borrar las viejas cuando todo funcione.
- `gridflow.log` es lo que la app anota sobre sus propios errores, y `gridflow.log.1` el anterior. Cada uno mide 5 MB como máximo.
- `prefs.json` tiene el idioma, el modo y cosas así.

**Acerca de** muestra estas carpetas, y **Abrir la carpeta del registro de la app** abre la del registro. La sesión, y el token de Banxico si usas uno, están en el almacén seguro del sistema (el Administrador de credenciales de Windows, el llavero de la Mac, o GNOME Keyring o KWallet en Linux), con el nombre `GridFlow`.

Para guardar todo en otra carpeta, arranca GridFlow con la variable de entorno `GRIDFLOW_DATA_DIR` apuntando a ella.

## Cerrar

Cierra GridFlow como cualquier otro programa. Si algo que escribiste no está registrado, te pregunta antes y nombra los formularios. En una Mac también pregunta con Cmd+Q, con **Salir** en el Dock y al cerrar la sesión, que entonces se detiene hasta que respondas.

En Windows y Linux, apagar la computadora o cerrar la sesión no pregunta: lo registrado queda a salvo, pero lo que solo está escrito se pierde.

## Actualizar

Al abrir, GridFlow busca en GitHub si hay una versión nueva y, si la hay, muestra su número. Una copia que se actualiza sola también muestra sus notas, en el idioma de la app, con un botón a las completas en GitHub, que están en inglés; con el `.deb` o en Arch ves el número y la dirección de las versiones en GitHub, donde están las notas completas. Tú decides cuándo: no se instala nada sin que presiones **Actualizar GridFlow**. Puedes ocultar el aviso con **×**, apagar la búsqueda con **Buscar versiones nuevas al abrir** en **Mi cuenta**, y buscar cuando quieras con **Buscar actualizaciones**, debajo.

| Cómo lo instalaste | Cómo se actualiza |
|---|---|
| Windows (`.msi`) | Desde la app |
| Mac (`.dmg`), en Aplicaciones | Desde la app |
| AppImage, en una carpeta tuya | Desde la app |
| `.deb` | La app te avisa. Descarga el `.deb` nuevo e instálalo como la primera vez |
| Arch | La app te avisa. Actualiza el paquete |

Una copia que tu usuario no puede reemplazar, como una de Windows fuera de la carpeta de tu usuario, también solo te avisa: actualízala de la misma manera en que se instaló.

**Antes de actualizar:**

- Lo que ya registraste está a salvo. Lo que escribiste en un formulario sin registrarlo se pierde, y la app lo dice antes de seguir.
- En Windows la actualización cierra todas las ventanas abiertas de ese GridFlow, también las que usan otra carpeta de datos. Antes, registra o termina lo que tengas en ellas.
- Haz un respaldo si los libros están en esta computadora. GridFlow también hace una copia solo cuando la versión nueva cambia el archivo, pero en el mismo disco. Una versión anterior no puede abrir los libros después de un cambio así.
- **Si usas un servidor, primero se actualiza el servidor.** Los dos primeros números de la app y del servidor deben ser iguales: 0.3 con 0.3. La app te avisa cuando tu servidor todavía no funciona con la versión nueva.

**En una Mac**, después de actualizar, macOS puede preguntar si GridFlow puede usar la información guardada en tu llavero, porque sin la firma de Apple ve cada versión como otro programa. Es tu sesión guardada: escribe la contraseña de tu Mac y presiona **Permitir siempre**. Si no lo permites, solo tienes que iniciar sesión otra vez. macOS también puede pedir permiso para que GridFlow cambie apps: está en **Configuración del Sistema → Privacidad y seguridad**, en la parte de administración de apps (App Management). La actualización se probó en las Mac de GitHub, donde no hay nadie enfrente que vea estas preguntas, así que pueden verse un poco distintas.

Si una actualización falla, se queda la versión que tenías. Siempre puedes descargar la nueva e instalarla encima de la anterior, como la primera vez; los datos se quedan.

## Quitar GridFlow

Primero haz un respaldo si los libros están en esta computadora. También cierra la sesión en la app, para que no quede guardada.

| Sistema | Cómo |
|---|---|
| Windows | **Configuración → Aplicaciones → Aplicaciones instaladas → GridFlow App → Desinstalar** |
| Mac | Mueve **GridFlow** de Aplicaciones a la basura |
| AppImage | Borra el archivo |
| Ubuntu y Debian | `sudo apt remove gridflow` |
| Arch | `sudo pacman -Rns gridflow-bin` |

**Tus datos se quedan**, para que puedas instalar GridFlow otra vez y seguir donde estabas.

**Para borrar también los datos**, cierra GridFlow y borra las carpetas de [Tus datos](#tus-datos). **Esto borra para siempre los libros de esta computadora.** Si los libros están en un servidor, ahí solo están tus preferencias y el registro de la app. Lo que está en el almacén seguro se borra en él: busca `GridFlow`.

Una actualización puede dejar sus descargas en `~/Library/Caches/velopack/GridFlowApp` en una Mac y en `~/.cache/gridflow/updates` en Linux. Puedes borrarlas cuando quieras, con GridFlow cerrado.

## Nadie puede iniciar sesión

Si los libros están en un servidor, consulta [su guía](DESPLIEGUE.md#olvidé-la-contraseña-del-dueño).

Si están en esta computadora y hay otro dueño, ese dueño inicia sesión y pone una contraseña nueva en **Usuarios**. Si ningún dueño puede, lo hace el comando `reset-owner` del programa `gridflow-api`. Ese programa solo se publica para Linux:

1. Cierra GridFlow y haz una copia de `gridflow.db` y de los archivos junto a él que empiezan igual.
2. Descarga `gridflow-api-<versión>-linux-x64.tar.gz`, de la misma versión que tu app, y desempácalo.
3. Ejecútalo sobre el archivo de los libros, con tu nombre de usuario en lugar de `maria`:

```sh
GRIDFLOW_DATABASE_URL="sqlite://$HOME/.local/share/gridflow/gridflow.db" ./gridflow-api reset-owner maria
```

Pide la contraseña nueva dos veces, de 10 a 128 caracteres. **En Windows y en una Mac** no hay un programa publicado para esto: alguien con [Rust](https://rustup.rs) puede ejecutarlo desde el código fuente, como dice [la página de la API](API.md#olvidé-la-contraseña-del-dueño), o hacerlo en una computadora con Linux con una copia del archivo.
