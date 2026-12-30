// Guest only. Keep the four images read-locked while the acceptance tests run.
using System;
using System.IO;
using System.Diagnostics;
using System.Security.Cryptography;
using System.Security.Principal;
using Microsoft.Win32;

class P62Guest {
    static readonly string Root = @"C:\HappRS-Lab\@TAG@";
    static FileStream Lock(string name, string expected) {
        var file = File.OpenRead(Path.Combine(Root, name));
        using (var sha = SHA256.Create()) {
            if (BitConverter.ToString(sha.ComputeHash(file)).Replace("-", "") != expected)
                throw new InvalidDataException(name);
        }
        return file;
    }
    static bool Run(string test) {
        var info = new ProcessStartInfo(Path.Combine(Root,"p34-tests.exe"),
            "--ignored --exact xray::live::recovery::" + test + " --nocapture");
        info.UseShellExecute = false;
        info.WorkingDirectory = Root;
        info.EnvironmentVariables["HAPPRS_GUEST_CHECK"] = "HappRS-P3";
        info.EnvironmentVariables["HAPPRS_RECOVERY_CHECK"] = "P62";
        using (var child = Process.Start(info)) {
            child.WaitForExit();
            return child.ExitCode == 0;
        }
    }
    static int Main(string[] args) {
        if (!Object.Equals(Registry.GetValue(
            @"HKEY_LOCAL_MACHINE\SOFTWARE\Microsoft\Virtual Machine\Guest\Parameters",
            "VirtualMachineName", null), "HappRS-P3")) return 1;
        using (Lock("happrs.exe","@APP@"))
        using (Lock("p34-tests.exe","@TEST@"))
        using (Lock("xray.exe","@CORE@"))
        using (Lock("wintun.dll","@DLL@")) {
            bool admin = new WindowsPrincipal(WindowsIdentity.GetCurrent()).IsInRole(WindowsBuiltInRole.Administrator);
            if (!admin && args.Length == 0 && Run("no_admin")) {
                Process.Start(new ProcessStartInfo(Process.GetCurrentProcess().MainModule.FileName, "elevated") {
                    UseShellExecute = true, Verb = "runas"
                });
                return 0;
            }
            if (!admin || args.Length != 1 || args[0] != "elevated") {
                Console.WriteLine("Run normally first. Non-admin test required. Press Enter.");
                Console.ReadLine();
                return 2;
            }
            bool ok = Run("matrix");
            Console.WriteLine("P62 matrix passed: " + ok + ". Press Enter.");
            Console.ReadLine();
            return ok ? 0 : 3;
        }
    }
}
