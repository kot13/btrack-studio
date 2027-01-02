use super::Error;

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Self::Upload(format!(
            "Ошибка временных файлов на Mac. Проверьте свободное место и доступ к библиотеке. {e}"
        ))
    }
}

impl Error {
    pub fn upload_message(&self) -> String {
        let code = match self {
            Self::Upload(text) | Self::Exhausted(text) => return text.clone(),
            Self::Cancelled => {
                return "Загрузка отменена. Уже сохранённые треки останутся на карте.".into();
            }
            Self::Mismatch(_) => return self.message(),
            Self::Timeout => "TIMEOUT",
            Self::Device(s) => s,
            Self::Invalid(s) | Self::Port(s) => s,
        };
        let advice = match code {
            "PLAYER_BUSY" => {
                "Остановите воспроизведение на устройстве. Пауза тоже блокирует загрузку."
            }
            "UNSAVED" => "Дождитесь сохранения настроек.",
            "FIRMWARE" => "Требуется совместимая прошивка BTrack BT17C/1 или BT17B/1.",
            "NO_SPACE" => "На карте недостаточно места для всей загрузки.",
            "SD_PREALLOC" => {
                "На microSD не удалось выделить непрерывный участок. Используйте другую карту."
            }
            "CARD_LAYOUT" => {
                "Проверьте карту памяти. Нужны папки BTRACK/library и BTRACK/playlists."
            }
            "CATALOG_FULL" | "ID_FULL" => {
                "Библиотека заполнена. Максимум 256 треков и 24 плейлиста."
            }
            "CATALOG" | "SD_INIT" | "SD_SPACE" => "Проверьте карту памяти и папки библиотеки.",
            "SD_READ" | "SD_REOPEN" => "Ошибка чтения microSD. Проверьте карту памяти.",
            "RECOVERY" | "SD_CLEANUP" => {
                "Проверьте карту памяти. Не удаляйте журнал BT17B. Повторите подключение для восстановления."
            }
            "CHANGED" | "CONFLICT" | "STALE" | "HAVE" => {
                "Содержимое карты изменилось или расходится с журналом. Проверьте библиотеку и повторите подключение."
            }
            "LIMIT" => "Размер WAV превышает 1 ГиБ. Используйте экспорт в папку.",
            "WAV" => "Проверьте WAV. Нужен PCM16, 44 100 Гц и от 1 до 16 каналов.",
            "JSON" | "FORMAT" => {
                "Проверьте WAV и JSON экспорта, названия, каналы и ссылки плейлиста."
            }
            "CHECKED" | "CRC" | "FILE_CRC" => {
                "Контрольные суммы файла не совпали. Проверьте карту и кабель."
            }
            "SAVED" => {
                "Сохранение не подтверждено. Повторите подключение для проверки по ключу операции."
            }
            "DONE" => "Нет подтверждения обновления библиотеки. Повторите подключение.",
            "BUSY" | "PORT" | "PORT_CHECK" | "USB_CLOSED" | "TIMEOUT" | "IDLE" => {
                return self.message();
            }
            code if code.starts_with("SD_") => "Ошибка записи на microSD. Проверьте карту памяти.",
            _ => "Ошибка обмена с BTrack. Проверьте кабель и версию прошивки.",
        };
        format!("{advice} · {code}")
    }
}
