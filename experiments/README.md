# Архив первоначальных замеров

Эти эксперименты с Python сохранены для сопоставления с прежней реализацией. Для сборки и запуска актуальной версии используйте [инструкцию Rust и ONNX Runtime](../README.md#сборка-и-проверка). Приложение не обращается к этому каталогу.

Это эксперименты для оценки скорости и совместимости формата. Только входной стерео WAV PCM16, 44 100 Гц. Все пути вывода указывают на временную папку. Аудио не отправляется по сети. Для первого запуска нужен интернет, чтобы получить пакеты и веса. В проекте нет аудиозаписей, весов или исходников BTrack.

## Подготовка на Mac

Запуск из корня BTrack Studio в одном окне терминала. Нужны Python 3.12 и uv. Замените значение WAV на путь к своему материалу. Простой тест темпа требует только NumPy.

```sh
WORK=$(mktemp -d)
WAV="/path/to/input.wav"
uv venv --python 3.12 "$WORK/venv"
PYTHON="$WORK/venv/bin/python"
uv pip install --python "$PYTHON" numpy==2.1.3 librosa==0.11.0 tensorflow==2.19.1
"$PYTHON" -B experiments/check_tempo.py
"$PYTHON" -B experiments/tempo.py "$WAV"
"$PYTHON" -B experiments/beats.py "$WAV"
```

[tempo.py](tempo.py) измеряет изменения спектра, оценивает период автокорреляцией и уточняет его по пику спектра огибающей. Ищет постоянный темп 60–201 BPM. Печатает также независимые оценки для полных 30-секундных отрезков. Уточнение предполагает ровный пульс. Цифры после запятой указывают результат вычисления, а не гарантированную точность.

[beats.py](beats.py) использует [librosa.beat.beat_track](https://librosa.org/doc/0.11.0/generated/librosa.beat.beat_track.html). Линейная аппроксимация найденных долей даёт вторую оценку среднего темпа. Отклонения от этой прямой измеряют регулярность найденной сетки. Для измерения точности нужна размеченная запись. Ни один скрипт не определяет автоматически первую долю такта.

## Четыре стереопартии и экспорт

Берём [архив Deezer](https://github.com/deezer/spleeter/releases/tag/v1.4.0) и сверяем [контрольную сумму](https://github.com/deezer/spleeter/releases/download/v1.4.0/checksum.json). Используем только тензоры модели. Скрипт не запускает код из архива.

```sh
curl -fL https://github.com/deezer/spleeter/releases/download/v1.4.0/4stems.tar.gz -o "$WORK/4stems.tar.gz"
echo "3adb4a50ad4eb18c7c4d65fcf4cf2367a07d48408a5eb7d03cd20067429dfaa8  $WORK/4stems.tar.gz" | shasum -a 256 -c - &&
  tar -xzf "$WORK/4stems.tar.gz" -C "$WORK" model.index model.data-00000-of-00001
"$PYTHON" -B experiments/stems.py "$WAV" "$WORK/model" "$WORK/BTRACK"
```

[stems.py](stems.py) — собственный тестовый запуск на CPU по [схеме U-Net](https://github.com/deezer/spleeter/blob/master/spleeter/model/functions/unet.py), [конфигурации 4stems](https://github.com/deezer/spleeter/blob/master/spleeter/resources/4stems.json) и [правилам расчёта масок](https://github.com/deezer/spleeter/blob/master/spleeter/model/__init__.py). Эталонное совпадение с CLI Deezer не проверялось. Модель обрабатывает 512 кадров спектрограммы за шаг. Исходная запись загружается целиком. Выход собирается последовательно с перекрытием окон. Единый коэффициент 0,5 перед переводом в PCM16 даёт запас по уровню.

Скрипт создаёт только новую папку. Для повторного прогона задайте другую пустую родительскую папку. Описание выходов — в [схеме BT15B](../docs/bt15b.md). При прерывании может остаться неполная папка. Не записывайте результат этого эксперимента поверх рабочей карты.

## Проверка с кодом плеера

Нужна локальная копия [kot13/btrack](https://github.com/kot13/btrack/tree/main) версии BT15B. Замените BTRACK_REPO на её путь.

```sh
BTRACK_REPO="/path/to/btrack"
python3 "$BTRACK_REPO/tools/btrack.py" "$WORK/BTRACK" list
clang++ -std=c++17 -O2 -I"$BTRACK_REPO/firmware/BTrack_15B" experiments/check_bt15b.cpp -o "$WORK/check_bt15b"
"$WORK/check_bt15b" "$WORK"
```

[check_bt15b.cpp](check_bt15b.cpp) использует Engine.h, Catalog.h и Mixer.h без изменений. Файловые операции и аудиовыход заменены обёртками для компьютера. Проверяется только созданный пример с одним треком и одним плейлистом. Прогон читает все кадры и проверяет отсутствие перегрузок на выходах при заводских уровнях. Он не измеряет скорость карты, реальное время аудиопрерываний и качество аналогового звука.
