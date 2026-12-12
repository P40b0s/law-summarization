//! Линковка Tesseract:
//! - `TESSERACT_STATIC_DIR` задан - статические `libtesseract.a` и `libleptonica.a` из этой директории и
//!   статическая стандартная библиотека C++ (релиз под musl собирается в Alpine, см. `build/Containerfile.musl`);
//! - иначе системная библиотека через pkg-config (разработка: `dnf install tesseract-devel leptonica-devel`)

fn main()
{
    println!("cargo:rerun-if-env-changed=TESSERACT_STATIC_DIR");
    if let Ok(dir) = std::env::var("TESSERACT_STATIC_DIR")
    {
        println!("cargo:rustc-link-search=native={}", dir);
        println!("cargo:rustc-link-lib=static=tesseract");
        println!("cargo:rustc-link-lib=static=leptonica");
        // Tesseract на C++: rustc ищет статические библиотеки только в путях -L, путь к libstdc++.a
        // спрашивается у компилятора C++ (в Alpine - пакет g++)
        let cxx = std::env::var("CXX").unwrap_or_else(|_| "c++".to_owned());
        let output = std::process::Command::new(&cxx).arg("-print-file-name=libstdc++.a").output()
            .unwrap_or_else(|e| panic!("Не удалось запустить {} для поиска libstdc++.a: {}", cxx, e));
        let path = std::path::PathBuf::from(String::from_utf8_lossy(&output.stdout).trim());
        match path.parent().filter(|_| path.is_absolute())
        {
            Some(dir) => println!("cargo:rustc-link-search=native={}", dir.display()),
            None => panic!("{} не знает, где libstdc++.a (ответ: {:?})", cxx, path),
        }
        println!("cargo:rustc-link-lib=static=stdc++");
        return;
    }
    if let Err(e) = pkg_config::Config::new().atleast_version("5.0").probe("tesseract")
    {
        panic!("Не найден Tesseract 5 (pkg-config tesseract): {}. Установите tesseract-devel и leptonica-devel \
            или укажите TESSERACT_STATIC_DIR со статическими libtesseract.a и libleptonica.a", e);
    }
    // leptonica вызывается напрямую (setMsgSeverity), а не только через Tesseract
    if let Err(e) = pkg_config::Config::new().probe("lept")
    {
        panic!("Не найдена leptonica (pkg-config lept): {}. Установите leptonica-devel", e);
    }
}
