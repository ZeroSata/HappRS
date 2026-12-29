// Synthetic by default. Only a separate LIVE_TUN build tests the selected 8bit server.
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
            Process.Start(new ProcessStartInfo(Process.GetCurrentProcess().MainModule.FileName) {
                UseShellExecute = true, Verb = "runas"
            });
            return 0;
        }
        Verify("xray.exe","@CORE@");
        Verify("wintun.dll","@DLL@");
        var check = new ProcessStartInfo(Verify("p34-tests.exe","@TEST@"),
#if LIVE_TUN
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
        using (var test = Process.Start(check)) {
            test.WaitForExit();
            Console.WriteLine("TUN check exit code: " + test.ExitCode + ". Press Enter.");
            Console.ReadLine();
            return test.ExitCode;
        }
    }
}
