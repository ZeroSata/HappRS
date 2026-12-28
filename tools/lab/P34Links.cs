// Optional, guest-only registration. Never replace another application's handler.
using System;
using System.IO;
using System.Security.Cryptography;
using System.Windows.Forms;
using Microsoft.Win32;

class P34Links {
    const string Key = @"Software\Classes\happ";
    const string Action = @"shell\open\command";
    const string App = @"C:\HappRS-Lab\@TAG@\happrs.exe";
    const string Command = "\"" + App + "\" --open-url \"%1\"";
    const string Title = "HappRS · Ссылки в HappRS-P3";

    static bool Confirm(string question) {
        return MessageBox.Show(question, Title, MessageBoxButtons.YesNo,
            MessageBoxIcon.Question, MessageBoxDefaultButton.Button2) == DialogResult.Yes;
    }

    static bool Exists(RegistryKey parent, string path) {
        using (var k = parent.OpenSubKey(path)) { return k != null; }
    }

    static bool Ours() {
        using (var k = Registry.CurrentUser.OpenSubKey(Key))
        using (var a = Registry.CurrentUser.OpenSubKey(Key + "\\" + Action)) {
            return k != null && a != null && Object.Equals(k.GetValue("HappRS-Lab"), "@TAG@")
                && Object.Equals(a.GetValue(null), Command);
        }
    }

    static void Run() {
        if (!Object.Equals(Registry.GetValue(
            @"HKEY_LOCAL_MACHINE\SOFTWARE\Microsoft\Virtual Machine\Guest\Parameters",
            "VirtualMachineName", null), "HappRS-P3")) {
            MessageBox.Show("Только для ВМ HappRS-P3.", Title); return;
        }
        if (Ours()) {
            if (Confirm("Эта сборка уже открывает ссылки happ://. Убрать её привязку?") && Ours()) {
                Registry.CurrentUser.DeleteSubKeyTree(Key);
                MessageBox.Show("Привязка этой сборки удалена.", Title);
            }
            return;
        }
        using (var sha = SHA256.Create())
        using (var stream = File.OpenRead(App)) {
            if (BitConverter.ToString(sha.ComputeHash(stream)).Replace("-", "") != "@APP@")
                throw new InvalidDataException();
        }
        if (!Confirm("Открывать ссылки happ:// в HappRS для текущего пользователя ВМ?\n" +
            "Загрузка подписки потребует подтверждения. Для отмены привязки запустите эту утилиту снова.")) return;
        if (Exists(Registry.ClassesRoot, "happ") || Exists(Registry.CurrentUser, Key)
            || Exists(Registry.CurrentUser, @"Software\Microsoft\Windows\Shell\Associations\UrlAssociations\happ\UserChoice")) {
            MessageBox.Show("Для happ:// уже есть обработчик. Настройки сохранены без изменений.", Title);
            return;
        }
        using (var k = Registry.CurrentUser.CreateSubKey(Key)) {
            k.SetValue("", "URL:HappRS");
            k.SetValue("HappRS-Lab", "@TAG@");
            k.SetValue("URL Protocol", "");
            using (var icon = k.CreateSubKey("DefaultIcon")) icon.SetValue("", "\"" + App + "\",0");
            using (var a = k.CreateSubKey(Action)) a.SetValue("", Command);
        }
        if (!Ours()) throw new IOException();
        MessageBox.Show("Готово. Вернитесь в браузер и повторите добавление. Подтвердите открытие HappRS.", Title);
    }
    [STAThread]
    static void Main() {
        try { Run(); }
        catch (Exception e) { MessageBox.Show("Ошибка привязки — " + e.GetType().Name, Title); }
    }
}
