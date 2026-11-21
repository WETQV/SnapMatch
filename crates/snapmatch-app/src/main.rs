//! Запуск окна на компьютере; вся программа — в библиотеке (её же берёт сборка для телефона).

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    snapmatch_app::run();
}
