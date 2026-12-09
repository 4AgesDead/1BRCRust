use std::collections::HashMap;
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::thread;
use std::time::Instant;

/// Быстрый парсинг десятичного числа вида "-8.8", "12", "+3.5".
/// Возвращает None, если формат не подходит — тогда вызывающий код
/// откатывается на стандартный str::parse().
#[inline]
fn parse_temp_fast(bytes: &[u8]) -> Option<f64> {
    if bytes.is_empty() {
        return None;
    }
    let (neg, mut i) = match bytes[0] {
        b'-' => (true, 1),
        b'+' => (false, 1),
        _ => (false, 0),
    };
    if i >= bytes.len() {
        return None;
    }

    let mut int_part: u64 = 0;
    let mut digits = 0;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        int_part = int_part
            .saturating_mul(10)
            .saturating_add((bytes[i] - b'0') as u64);
        digits += 1;
        i += 1;
    }
    if digits == 0 {
        return None;
    }

    let mut val = int_part as f64;
    if i < bytes.len() && bytes[i] == b'.' {
        i += 1;
        let mut frac: u64 = 0;
        let mut scale = 1.0f64;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            frac = frac
                .saturating_mul(10)
                .saturating_add((bytes[i] - b'0') as u64);
            scale *= 10.0;
            i += 1;
        }
        if scale > 1.0 {
            val += frac as f64 / scale;
        }
    }
    if i != bytes.len() {
        return None; // мусор после числа
    }
    Some(if neg { -val } else { val })
}

/// Обрабатывает свой байтовый диапазон [start, end) файла.
/// Поток, чей диапазон начинается в середине строки, отбрасывает остаток
/// этой строки (её полностью обрабатывает предыдущий поток).
/// Возвращает (список городов с суммами и количеством), число строк, число ошибок.
fn worker(
    path: &str,
    thread_id: usize,
    start: u64,
    end: Option<u64>,
    buf_cap: usize,
) -> (Vec<(String, f64, u64)>, u64, u64) {
    let t0 = Instant::now();

    let mut file = File::open(path).expect("не удалось открыть файл");
    file.seek(SeekFrom::Start(start)).expect("не удалось перейти к позиции");
    let mut reader = BufReader::with_capacity(buf_cap, file);

    // Локальный кэш городов: линейный поиск по несколько десяткам имён
    // намного дешевле, чем HashMap + аллокация String на каждую строку
    let mut cities: Vec<String> = Vec::new();
    let mut sums: Vec<f64> = Vec::new();
    let mut counts: Vec<u64> = Vec::new();

    let mut line_buf: Vec<u8> = Vec::with_capacity(256);
    let mut pos = start; // абсолютная позиция начала следующей строки
    let mut lines: u64 = 0;
    let mut errors: u64 = 0;

    // Если диапазон начинается в середине строки — отбрасываем её остаток
    if start > 0 {
        let mut probe = File::open(path).expect("не удалось открыть файл");
        probe.seek(SeekFrom::Start(start - 1)).expect("seek");
        let mut prev = [0u8; 1];
        probe.read_exact(&mut prev).expect("чтение пробного байта");

        if prev[0] == b'\n' {
            // LF-конец предыдущей строки — мы ровно на границе строки, ок
        } else if prev[0] == b'\r' {
            // CRLF: предыдущая строка закончилась на '\r', сам '\n' может
            // стоять по адресу start — проверим
            let mut cur = [0u8; 1];
            probe.seek(SeekFrom::Start(start)).expect("seek");
            if probe.read_exact(&mut cur).is_ok() && cur[0] == b'\n' {
                pos = start + 1; // ('\r' был концом прошлой строки, '\n' тоже)
            }
            // иначе мы в середине строки — отбрасываем ниже
        }

        if pos == start && !(prev[0] == b'\n') {
            // мы внутри строки: читаем и отбрасываем до конца текущей строки
            loop {
                line_buf.clear();
                let n = reader.read_until(b'\n', &mut line_buf).expect("чтение");
                pos += n as u64;
                if n == 0 || line_buf.last() == Some(&b'\n') {
                    break;
                }
            }
        }
    }

    loop {
        // Обрабатываем строки, начало которых попадает в [start, end)
        if let Some(e) = end {
            if pos >= e {
                break;
            }
        }

        line_buf.clear();
        let n = reader.read_until(b'\n', &mut line_buf).expect("чтение");
        if n == 0 {
            break; // конец файла
        }
        pos += n as u64;
        lines += 1;

        // обрезаем \n / \r в конце
        let mut e = line_buf.len();
        while e > 0 && (line_buf[e - 1] == b'\n' || line_buf[e - 1] == b'\r') {
            e -= 1;
        }
        let trimmed = &line_buf[..e];

        // ищем первый пробел: город | температура
        let space = match trimmed.iter().position(|&b| b == b' ') {
            Some(p) => p,
            None => {
                errors += 1;
                continue;
            }
        };

        let city_bytes = &trimmed[..space];
        let temp_bytes = &trimmed[space + 1..];

        let temp = match parse_temp_fast(temp_bytes) {
            Some(t) => t,
            None => match std::str::from_utf8(temp_bytes)
                .ok()
                .and_then(|s| s.parse::<f64>().ok())
            {
                Some(t) => t,
                None => {
                    errors += 1;
                    continue;
                }
            },
        };

        // индекс города через локальный кэш
        let mut id = cities.len();
        for (i, c) in cities.iter().enumerate() {
            if c.as_bytes() == city_bytes {
                id = i;
                break;
            }
        }
        if id == cities.len() {
            cities.push(String::from_utf8_lossy(city_bytes).into_owned());
            sums.push(0.0);
            counts.push(0);
        }
        sums[id] += temp;
        counts[id] += 1;

        if lines % 100_000_000 == 0 {
            eprintln!(
                "  [поток {}] {} млн строк ({:.0} сек)",
                thread_id,
                lines / 1_000_000,
                t0.elapsed().as_secs_f64()
            );
        }
    }

    let result: Vec<(String, f64, u64)> = cities
        .into_iter()
        .zip(sums)
        .zip(counts)
        .map(|((city, sum), count)| (city, sum, count))
        .collect();

    (result, lines, errors)
}

fn main() {
    let total_start = Instant::now();

    let args: Vec<String> = std::env::args().collect();
    let input_path = args.get(1).map(|s| s.as_str()).unwrap_or("temperatures.txt");

    // число потоков: по умолчанию — все логические ядра CPU,
    // можно переопределить вторым аргументом
    let mut threads = thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4);
    if let Some(t) = args.get(2).and_then(|s| s.parse::<usize>().ok()) {
        if t > 0 {
            threads = t;
        }
    }

    let file_len = std::fs::metadata(input_path)
        .expect("не удалось получить размер файла")
        .len();

    if file_len == 0 {
        eprintln!("Файл пуст.");
        return;
    }

    threads = threads.min(file_len as usize).clamp(1, 64);

    eprintln!(
        "Чтение файла '{}' ({} байт, потоков: {})...",
        input_path, file_len, threads
    );

    let path = std::sync::Arc::from(input_path);
    let chunk = file_len / threads as u64;
    let buf_cap = 8 * 1024 * 1024; // 8 МБ на поток

    // Запускаем потоки: каждый читает свой диапазон байт файла
    let parts: Vec<(Vec<(String, f64, u64)>, u64, u64)> = thread::scope(|s| {
        let handles: Vec<_> = (0..threads)
            .map(|i| {
                let path = std::sync::Arc::clone(&path);
                let start = (i as u64) * chunk;
                let end = if i == threads - 1 {
                    None // последний поток читает до конца файла
                } else {
                    Some(start + chunk)
                };
                s.spawn(move || worker(&path, i, start, end, buf_cap))
            })
            .collect();
        handles
            .into_iter()
            .map(|h| h.join().expect("поток паниковал"))
            .collect()
    });

    // Склеиваем результаты всех потоков
    let mut total_lines: u64 = 0;
    let mut total_errors: u64 = 0;
    let mut merged: HashMap<String, (f64, u64)> = HashMap::new();

    for (cities, lines, errors) in parts {
        total_lines += lines;
        total_errors += errors;
        for (city, sum, count) in cities {
            let entry = merged.entry(city).or_insert((0.0, 0));
            entry.0 += sum;
            entry.1 += count;
        }
    }

    eprintln!(
        "Всего обработано {} строк, ошибок парсинга: {}",
        total_lines, total_errors
    );
    eprintln!("Уникальных городов: {}", merged.len());
    eprintln!();

    // Считаем среднее и сортируем по убыванию средней температуры
    let mut results: Vec<(String, f64)> = merged
        .into_iter()
        .map(|(city, (sum, count))| {
            let avg = if count > 0 { sum / count as f64 } else { 0.0 };
            (city, avg)
        })
        .collect();

    results.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));

    // Вывод: только город и средняя температура
    println!("{:<25} {:>15}", "Город", "Среднее");
    println!("{}", "-".repeat(42));

    for (city, avg) in &results {
        println!("{:<25} {:>15.1}", city, avg);
    }

    // Общая средняя температура по всем городам
    let total_avg: f64 = results.iter().map(|r| r.1).sum::<f64>() / results.len() as f64;
    println!("{}", "-".repeat(42));
    println!("{:<25} {:>15.1}", "ИТОГО (средняя по городам)", total_avg);

    // Время выполнения
    let elapsed = total_start.elapsed();
    let secs = elapsed.as_secs_f64();
    println!();
    eprintln!("Время выполнения: {:.2} сек ({:.2} мин)", secs, secs / 60.0);
    if secs > 0.0 {
        eprintln!(
            "Скорость: {:.0} строк/сек",
            total_lines as f64 / secs
        );
    }
}