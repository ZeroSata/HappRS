// Synthetic by default. Live tests require a separate build.
using System;
using System.IO;
using System.Diagnostics;
using System.Security.Cryptography;
using System.Security.Principal;
using Microsoft.Win32;

class P60Guest {
    static readonly string Root = @"C:\HappRS-Lab\@TAG@";
    static string Verify(string file, string sha) {
        string path = Path.Combine(Root, file);
        using (var hash = SHA256.Create())
        using (var input = File.OpenRead(path)) {
            if (BitConverter.ToString(hash.ComputeHash(input)).Replace("-", "") != sha)
                throw new InvalidDataException();
        }
        return path;
    }
    static int Main() {
        if (!Object.Equals(Registry.GetValue(
            @"HKEY_LOCAL_MACHINE\SOFTWARE\Microsoft\Virtual Machine\Guest\Parameters",
            "VirtualMachineName", null), "HappRS-P3")) return 1;
        if (!new WindowsPrincipal(WindowsIdentity.GetCurrent()).IsInRole(WindowsBuiltInRole.Administrator)) {
            var elevated = Process.Start(new ProcessStartInfo(Process.GetCurrentProcess().MainModule.FileName) {
                UseShellExecute = true, Verb = "runas"
            });
#if ROUTING_CHECK || LIVE_GEO || MAINTENANCE
            elevated.WaitForExit();
            if (elevated.ExitCode != 0) return elevated.ExitCode;
#endif
#if ROUTING_CHECK
            var gui = new ProcessStartInfo(Verify("happrs.exe","@APP@"), "--wgpu") {
                UseShellExecute = false, WorkingDirectory = Root
            };
            gui.EnvironmentVariables["LOCALAPPDATA"] = Path.Combine(
                Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "@TAG@", "editor");
            Process.Start(gui);
#endif
            return 0;
        }
        Verify("xray.exe","@CORE@");
        Verify("wintun.dll","@DLL@");
        var check = new ProcessStartInfo(Verify("p34-tests.exe","@TEST@"),
#if ROUTING_CHECK || LIVE_GEO || MAINTENANCE
#if MAINTENANCE
            "--ignored --exact ui::maintenance::live::p71_guest --nocapture");
#elif LIVE_GEO
            "--ignored --exact xray::live::routes::categories::p65_guest --nocapture");
        Verify("geoip.dat","@IP@");
        Verify("geosite.dat","@SITE@");
#else
            "--ignored --exact xray::live::routes::p63_guest --nocapture");
#endif
        if (Process.GetProcessesByName("happrs").Length != 0 ||
            Process.GetProcessesByName("xray").Length != 0) return 2;
        var local = Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData);
        var run = Path.Combine(local, "@TAG@");
        check.EnvironmentVariables["LOCALAPPDATA"] = Path.Combine(run, Guid.NewGuid().ToString("N"));
        check.EnvironmentVariables["HAPPRS_EDITOR"] = Path.Combine(run, "editor");
        check.EnvironmentVariables["HAPPRS_SOURCE"] = Path.Combine(local, "HappRS", "catalog.db");
#elif LIVE_TUN
            "--ignored --exact xray::live::p61_guest --nocapture");
        check.EnvironmentVariables["HAPPRS_LIVE_TUN"] = "8bit";
        using (var power = Process.Start(new ProcessStartInfo(
            Path.Combine(Environment.SystemDirectory,"powercfg.exe"), "/a") { UseShellExecute = false })) {
            power.WaitForExit();
        }
#else
            "--ignored --exact xray::lab::p60_guest --nocapture");
#endif
        check.UseShellExecute = false;
        check.WorkingDirectory = Root;
        check.EnvironmentVariables["HAPPRS_GUEST_CHECK"] = "HappRS-P3";
#if MAINTENANCE
        check.EnvironmentVariables["HAPPRS_P71_RESULT"] = Path.Combine(run, Guid.NewGuid().ToString("N"));
#endif
        using (var test = Process.Start(check)) {
            test.WaitForExit();
            Console.WriteLine("Guest check exit code: " + test.ExitCode);
#if ROUTING_CHECK || LIVE_GEO || MAINTENANCE
#if MAINTENANCE
            if (test.ExitCode == 0 && File.Exists(check.EnvironmentVariables["HAPPRS_P71_RESULT"])) {
                System.Windows.Forms.MessageBox.Show(
                    File.ReadAllText(check.EnvironmentVariables["HAPPRS_P71_RESULT"]), "@TAG@");
            }
#else
            if (test.ExitCode == 0) System.Threading.Thread.Sleep(12000);
#endif
            else Console.ReadLine();
#else
            Console.ReadLine();
#endif
            return test.ExitCode;
        }
    }
}
