use std::fs::File;
use std::io::{BufWriter, Write};
use std::time::Instant;

/// Список городов Беларуси (50 штук).
/// Города выбираются случайно, поэтому повторяются по всему файлу
/// в разной (случайной) последовательности.
const CITIES: &[&str] = &[
    "Минск", "Гродно", "Брест", "Гомель", "Витебск", "Могилёв", "Бобруйск", "Барановичи",
    "Борисов", "Пинск", "Орша", "Мозырь", "Солигорск", "Новополоцк", "Лида", "Молодечно",
    "Полоцк", "Жлобин", "Светлогорск", "Речица", "Слуцк", "Жодино", "Слоним", "Кобрин",
    "Волковыск", "Калинковичи", "Сморгонь", "Рогачёв", "Осиповичи", "Горки", "Берёза",
    "Новогрудок", "Вилейка", "Дзержинск", "Кричев", "Ивацевичи", "Глубокое", "Поставы",
    "Лунинец", "Пружаны", "Лепель", "Мосты", "Щучин", "Ошмяны", "Столбцы", "Несвиж",
    "Заславль", "Фаниполь", "Смолевичи", "Шклов",
];

/// Количество строк в файле: 1 миллиард
const TOTAL_LINES: u64 = 1_000_000_000;

/// Простой LCG (линейный конгруэнтный генератор) для скорости.
/// Не криптографически стойкий, но достаточно случаен для этой задачи.
struct FastRng {
    state: u64,
}

impl FastRng {
    fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    #[inline]
    fn next_u64(&mut self) -> u64 {
        // Числа из Knuth's MMIX LCG
        self.state = self
            .state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        self.state
    }

    /// Случайный f64 в диапазоне [min, max]
    #[inline]
    fn next_f64(&mut self, min: f64, max: f64) -> f64 {
        let r = (self.next_u64() >> 11) as f64 / ((1u64 << 53) - 1) as f64;
        min + r * (max - min)
    }

    /// Случайный индекс [0, n)
    #[inline]
    fn next_index(&mut self, n: usize) -> usize {
        (self.next_u64() >> 33) as usize % n
    }
}

fn main() {
    let start = Instant::now();

    let args: Vec<String> = std::env::args().collect();
    let output_path = args.get(1).map(|s| s.as_str()).unwrap_or("temperatures.txt");
    let lines: u64 = args
        .get(2)
        .and_then(|s| s.parse().ok())
        .unwrap_or(TOTAL_LINES);

    eprintln!("Генерация {} строк в файл '{}'...", lines, output_path);

    // Пишем во временный файл и только в самом конце атомарно
    // переименовываем его в итоговый. Тогда temperatures.txt никогда
    // не бывает «недописанным» или повреждённым: читатель всегда
    // видит либо старую версию файла, либо новую целиком — даже если
    // параллельно запущено несколько генераторов.
    let tmp_path = format!("{}.{}.tmp", output_path, std::process::id());
    let file = File::create(&tmp_path).expect("Не удалось создать временный файл");
    // Буфер 4 МБ для скорости записи
    let mut writer = BufWriter::with_capacity(4 * 1024 * 1024, file);
    let mut rng = FastRng::new(42);

    let num_cities = CITIES.len();
    // Предварительно заполним буфер для ускорения
    let mut buf = String::with_capacity(64);

    for i in 0..lines {
        buf.clear();
        let city_idx = rng.next_index(num_cities);
        let temp = rng.next_f64(-10.0, 35.0);

        // Ручная формация строки для скорости: "City Temp\n"
        buf.push_str(CITIES[city_idx]);
        buf.push(' ');
        // Форматируем число с одним знаком после запятой
        write_temp(&mut buf, temp);
        buf.push('\n');

        writer
            .write_all(buf.as_bytes())
            .expect("Ошибка записи");

        if i > 0 && i % 100_000_000 == 0 {
            let elapsed = start.elapsed().as_secs_f64();
            eprintln!(
                "  Записано {} млн строк... (прошло {:.0} сек)",
                i / 1_000_000,
                elapsed
            );
        }
    }

    writer.flush().expect("Ошибка flush");
    drop(writer); // закрыть временный файл перед переименованием
    std::fs::rename(&tmp_path, output_path).expect("Не удалось переименовать файл");

    let elapsed = start.elapsed();
    let secs = elapsed.as_secs_f64();
    eprintln!("Готово! Файл: '{}'", output_path);
    eprintln!("Время выполнения: {:.2} сек ({:.2} мин)", secs, secs / 60.0);
    if secs > 0.0 {
        eprintln!("Скорость: {:.0} строк/сек", lines as f64 / secs);
    }
}

/// Быстрая и точная запись температуры с одним знаком после запятой.
/// Вся арифметика — в целых числах (десятом частях градуса):
/// округлили один раз при умножении на 10 — и больше с плавающей
/// точкой не работаем, так что пограничных случаев не существует.
fn write_temp(buf: &mut String, temp: f64) {
    // Температура в десятых долях градуса — целое число (-100 .. 350)
    let mut tenths = (temp * 10.0).round() as i64;

    if tenths < 0 {
        buf.push('-');
        tenths = -tenths;
    }

    let int_part = (tenths / 10) as u64;
    let frac = (tenths % 10) as u8; // всегда 0..=9

    // Записываем целую часть
    let mut tmp = [0u8; 20];
    let mut pos = 20;
    let mut val = int_part;
    if val == 0 {
        pos -= 1;
        tmp[pos] = b'0';
    } else {
        while val > 0 {
            pos -= 1;
            tmp[pos] = b'0' + (val % 10) as u8;
            val /= 10;
        }
    }
    buf.push_str(std::str::from_utf8(&tmp[pos..]).unwrap());

    // Записываем дробную часть (один знак)
    buf.push('.');
    buf.push((b'0' + frac) as char);
}