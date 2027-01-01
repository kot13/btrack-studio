# Сборка и проверка

[Документация](README.md) · [Установка готовой версии](../README.md)

## Сборка приложения на Mac

Для запуска достаточно `BTrack Studio.app` на Mac с Apple Silicon. Внутри приложения находятся модель и ONNX Runtime. Подготовка модели, сборка и работа редактора обходятся без Python, TensorFlow, NumPy и виртуального окружения.

Для сборки нужны инструменты Xcode, Rust из `rust-toolchain.toml` и сеть при первом получении зависимостей. Скрипт Cargo использует локальный Rust из `.tools`, если он установлен, иначе запускает системный Cargo.

```sh
scripts/mac-app.sh
open "target/BTrack Studio.app"
```

Для сборки установщика нужен также `jq`. Команда `scripts/mac-dmg.sh` создаёт оптимизированную сборку, монтирует образ для проверки и сохраняет DMG и его контрольную сумму SHA-256 в `target/dist/`. Для повторной локальной сборки без сети после загрузки зависимостей используйте `CARGO_NET_OFFLINE=true scripts/mac-dmg.sh`.

## Запуск из исходников

Для запуска из исходников выполните `sh scripts/setup-model.sh`, затем `scripts/cargo.sh run --locked`. При сборке .app подготовка модели запускается автоматически. Скрипт проверяет SHA-256 архивов и подготовленных файлов. Весами служит [Spleeter 4stems v1.4.0](https://github.com/deezer/spleeter/releases/tag/v1.4.0). Локальный [конвертер Rust](../tools/spleeter-onnx/src/main.rs) рассчитан на конкретный выпуск весов. Он создаёт `.models/4stems.onnx`. Библиотека [ONNX Runtime 1.24.2](https://github.com/microsoft/onnxruntime/releases/tag/v1.24.2) устанавливается в `.models/runtime`. Модель и библиотека копируются в `Contents/Resources` и `Contents/Frameworks` соответственно. При запуске .app редактор ищет их только внутри пакета.

[Модуль разделения](../crates/stems/src/lib.rs) выполняет прямое и обратное спектральные преобразования, запускает ONNX через `ort` на CPU и восстанавливает четыре стереопартии. Обработка идёт в фоновом задании с прогрессом. При отмене ожидается завершение текущего блока нейросети. Программа заменяет `stems.wav` только после успешной записи. Старые библиотеки и формат PCM16 с запасом громкости 6 дБ сохранены.

## Тесты

Запускайте тесты из корня BTrack Studio. Для ручной проверки интерфейса после подготовки модели используйте отдельную библиотеку. Команда `BTRACK_HOME="$(mktemp -d)" scripts/cargo.sh run --locked` создаст пустую библиотеку во временном каталоге.

```sh
scripts/cargo.sh test --workspace --locked
```

Три теста требуют дополнительных ресурсов. Запускайте их отдельно.

```sh
# Проверка системного выхода на тишине
scripts/cargo.sh test --locked system_output_advances -- --ignored

# Время загрузки песен из существующей тестовой библиотеки
BTRACK_BENCH_LIBRARY="/path/to/test-library" \
  scripts/cargo.sh test --locked time_library_load -- --ignored --nocapture

# Разделение и экспорт с локальной моделью после sh scripts/setup-model.sh
BTRACK_TEST_WAV="/path/to/test.wav" \
  scripts/cargo.sh test --locked local_model_to_card -- --ignored --nocapture
```

### Проверка экспорта кодом BT15B

Чтобы дополнительно прочитать экспортированную карту кодом прошивки, укажите в `BTRACK_REPO` каталог, содержащий папку `BTrack_15B`, а в `AUDIO_FILE` путь к тестовой записи. Тест использует временную библиотеку и включает клик.

```sh
mkdir -p target
clang++ -std=c++17 -O2 -I"$BTRACK_REPO/BTrack_15B" experiments/check_bt15b.cpp -o target/check_bt15b
BTRACK_TEST_WAV="$AUDIO_FILE" BTRACK_CHECK="$PWD/target/check_bt15b" \
  scripts/cargo.sh test --locked local_model_to_card -- --ignored --nocapture
```

На `test.wav` алгоритм Rust определил 105 BPM. Код BT15B на Mac прочитал девятиканальный WAV из 12 703 104 кадров, одну песню и один плейлист. Пропущенных записей и перегрузок не обнаружено. Испытания на устройстве ещё предстоят.

### Сравнение разделения с прежней версией

Для сравнения можно дополнительно передать в `BTRACK_REFERENCE` путь к восьмиканальному `stems.wav` старой версии для той же записи. Тест сверяет каждый сэмпл и допускает расхождение до двух единиц PCM16. На Mac с M1 для `test.wav` длиной 288,052 с максимальная разница составила одну единицу в каждом из восьми каналов. Разделение в Rust с загрузкой ONNX и сохранением результата заняло 12,23 с при уже открытом исходнике. Это замер на одной песне. Предыдущий эксперимент TensorFlow включал также запуск интерпретатора и чтение исходного файла.

## Публикация версии

Обновите версию приложения в `Cargo.toml`, синхронизируйте `Cargo.lock` и добавьте описание в `docs/releases/vX.Y.Z.md`. Закоммитьте эти изменения. Замените X.Y.Z номером выпуска и отправьте ветку и тег.

```sh
git push origin main
git tag -a vX.Y.Z -m "BTrack Studio X.Y.Z"
git push origin vX.Y.Z
```

[GitHub Actions](../.github/workflows/release.yml) проверяет совпадение версии с тегом, выполняет тесты, собирает и проверяет DMG на macOS, затем публикует GitHub Release с образом и файлом SHA-256. Для проверки скачайте оба файла в одну папку и выполните в ней `shasum -a 256 -c BTrack-Studio-X.Y.Z-macos-arm64.dmg.sha256`.

Для проверки сборки без публикации запустите **Release macOS DMG** вручную в GitHub Actions, выбрав ветку `main`. Публикация выполняется только при запуске на теге.

Если автоматический выпуск не состоялся, можно опубликовать сборку с Mac через GitHub CLI. В чистой рабочей копии соответствующего тега выполните `scripts/cargo.sh test --locked --workspace`, `scripts/mac-dmg.sh vX.Y.Z`, затем `scripts/publish-dmg.sh vX.Y.Z`. Понадобится доступ на запись в `kot13/btrack-studio`.
