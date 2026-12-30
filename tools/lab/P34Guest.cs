// Compile as a Windows .NET Framework console application during packaging.
// Only status codes and synthetic results go to the console.
using System;
using System.Diagnostics;
using System.IO;
using System.Net;
using System.Security.Cryptography;
using System.Text;
using Microsoft.Win32;

class P34Guest {
    static readonly string Root = @"C:\HappRS-Lab\@TAG@";
    static string Verify(string file, string expected) {
        string path = Path.Combine(Root, file);
        using (var sha = SHA256.Create())
        using (var stream = File.OpenRead(path)) {
            if (BitConverter.ToString(sha.ComputeHash(stream)).Replace("-", "") != expected)
                throw new InvalidDataException();
        }
        return path;
    }
    static bool Check(string label, string url, IWebProxy proxy, bool agent, string marker) {
        try {
            var req = (HttpWebRequest)WebRequest.Create(url);
            req.Proxy = proxy;
            req.AllowAutoRedirect = false;
            req.KeepAlive = false;
            req.Timeout = req.ReadWriteTimeout = 12000;
            if (agent) req.UserAgent = "HappRS/@VERSION@";
            using (var res = (HttpWebResponse)req.GetResponse()) {
                var chunk = new char[16384];
                using (var reader = new StreamReader(res.GetResponseStream())) {
                    var count = reader.ReadBlock(chunk, 0, chunk.Length);
                    bool ok = (int)res.StatusCode == 200 && count > 0 &&
                        new string(chunk, 0, count).Contains(marker);
                    Console.WriteLine("{0}: HTTP {1}, expected body {2}", label, (int)res.StatusCode, ok);
                    return ok;
                }
            }
        } catch (WebException e) {
            using (var r = e.Response as HttpWebResponse) {
                Console.WriteLine("{0}: {1} {2}", label, e.Status, r == null ? "" : "HTTP " + (int)r.StatusCode);
            }
            return false;
        }
    }
    static int Run() {
        if (!Object.Equals(Registry.GetValue(
            @"HKEY_LOCAL_MACHINE\SOFTWARE\Microsoft\Virtual Machine\Guest\Parameters",
            "VirtualMachineName", null), "HappRS-P3")) {
            Console.WriteLine("Only for HappRS-P3."); return 1;
        }
#if PORTABLE
        var control = new Uri("https://example.com/");
        var baseline = WebRequest.GetSystemWebProxy().GetProxy(control);
#endif
        string app = Verify("happrs.exe", "@APP@");
        string tests = Verify("p34-tests.exe", "@TEST@");
        Verify("xray.exe", "@CORE@");
#if GEO
        Verify("geoip.dat", "@IP@");
        Verify("geosite.dat", "@SITE@");
        var local = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),
            "@TAG@", Guid.NewGuid().ToString("N"));
        var seed = new ProcessStartInfo(tests, "--ignored --exact xray::geo::tests::p64_guest") {
            UseShellExecute = false, CreateNoWindow = true, WorkingDirectory = Root
        };
        seed.EnvironmentVariables["LOCALAPPDATA"] = local;
        seed.EnvironmentVariables["HAPPRS_GUEST_CHECK"] = "HappRS-P3";
        using (var test = Process.Start(seed)) {
            test.WaitForExit();
            if (test.ExitCode != 0 || !File.Exists(Path.Combine(local, "HappRS", "catalog.db"))) return 5;
        }
        var editor = new ProcessStartInfo(app, "--wgpu") {
            UseShellExecute = false, CreateNoWindow = true, WorkingDirectory = Root
        };
        editor.EnvironmentVariables["LOCALAPPDATA"] = local;
        using (Process.Start(editor)) { return 0; }
#else
        Console.WriteLine("HappRS @TAG@ | SHA256 OK | HTTPS TLS 1.2");
        ServicePointManager.SecurityProtocol = SecurityProtocolType.Tls12;
        var check = new ProcessStartInfo(tests, "--ignored --exact xray::lab::p34_guest");
        check.UseShellExecute = false;
#if GUI
        check.CreateNoWindow = true;
#endif
        check.WorkingDirectory = Root;
        check.EnvironmentVariables["HAPPRS_GUEST_CHECK"] = "HappRS-P3";
        using (var test = Process.Start(check)) {
            test.WaitForExit();
            if (test.ExitCode != 0) {
                Console.WriteLine("Check failed. Re-open HappRS for proxy recovery.");
                return 2;
            }
        }
#if PORTABLE
        check.Arguments = "--test-threads=1";
#else
        check.Arguments = "p43_ --test-threads=1";
#endif
        using (var test = Process.Start(check)) {
            test.WaitForExit();
            if (test.ExitCode != 0) {
                Console.WriteLine("Diagnostics checks failed.");
                return 5;
            }
        }
        Console.WriteLine("Core + guest proxy + recovery + diagnostics OK");
        const string ms = "https://www.microsoft.com/";
        const string example = "https://example.com/";
        const string body = "Example Domain";
        Check("Microsoft system, no UA", ms, WebRequest.GetSystemWebProxy(), false, "");
        Check("Microsoft direct, no UA", ms, null, false, "");
        Check("Microsoft direct, HappRS", ms, null, true, "");
        bool direct = Check("Control direct", example, null, true, body);
        if (!direct) { Console.WriteLine("Direct control unavailable. Route not verified."); return 3; }
#if PORTABLE
        string build = Convert.ToString(Registry.GetValue(
            @"HKEY_LOCAL_MACHINE\SOFTWARE\Microsoft\Windows NT\CurrentVersion","CurrentBuildNumber","?"));
        bool activation = System.Windows.Forms.MessageBox.Show(
            "Windows build " + build + "\nSHA256, proxy recovery, diagnostics and HTTPS passed.\nTest second launch and connection prompt?\nNo opens the portable client normally.",
            "HappRS @TAG@", System.Windows.Forms.MessageBoxButtons.YesNo) == System.Windows.Forms.DialogResult.Yes;
        var start = new ProcessStartInfo(app);
#else
        var start = new ProcessStartInfo(app, "--wgpu --xray --listen-links");
#endif
        start.UseShellExecute = false;
        start.WorkingDirectory = Root;
#if GUI
        start.CreateNoWindow = true;
#if PORTABLE
        using (var client = Process.Start(start)) {
            if (activation && client.WaitForInputIdle(15000)) {
                foreach (string args in new [] { "", "--open-url happ://connect" }) {
                    var second = new ProcessStartInfo(app, args);
                    second.WorkingDirectory = Root;
                    second.UseShellExecute = false;
                    using (var forwarded = Process.Start(second)) {
                        if (!forwarded.WaitForExit(10000) || forwarded.ExitCode != 0) {
                            System.Windows.Forms.MessageBox.Show("Activation check failed.", "HappRS @TAG@");
                            break;
                        }
                    }
                }
            }
            client.WaitForExit();
            if (client.ExitCode != 0) return 6;
        }
        if (WebRequest.GetSystemWebProxy().GetProxy(control) != baseline) return 7;
        foreach (var proc in Process.GetProcessesByName("xray")) {
            using (proc) {
                if (!proc.HasExited && String.Equals(proc.MainModule.FileName,
                    Path.Combine(Root, "xray.exe"), StringComparison.OrdinalIgnoreCase)) return 8;
            }
        }
        System.Windows.Forms.MessageBox.Show("Normal exit. Proxy route restored. No package Xray process.", "HappRS @TAG@");
        return 0;
#else
        using (Process.Start(start)) { return 0; }
#endif
#else
        using (var client = Process.Start(start)) {
            Console.WriteLine("Import only inside HappRS. Select VLESS TCP REALITY and click power.");
            Console.WriteLine("Press Enter here to check after connecting or switching. Close HappRS to finish.");
            while (!client.HasExited) {
                if (!Console.KeyAvailable) { System.Threading.Thread.Sleep(300); continue; }
                if (Console.ReadKey(true).Key != ConsoleKey.Enter) continue;
                var proxy = WebRequest.GetSystemWebProxy();
                var uri = new Uri(example);
                var target = proxy.GetProxy(uri);
                if (target == null || target.Host != "127.0.0.1" || target.Port != 10809 || proxy.IsBypassed(uri)) {
                    Console.WriteLine("System HTTP proxy not active for control."); continue;
                }
                Check("Control via system proxy", example, proxy, true, body);
            }
            Console.WriteLine("HappRS exit {0}", client.ExitCode);
        }
        return 0;
#endif
#endif
    }
    static int Main() {
#if GUI
        int code;
        try { code = Run(); }
        catch (Exception) { code = 4; }
        if (code != 0) System.Windows.Forms.MessageBox.Show(
            "Lab check failed (" + code + "). 1 VM, 2 proxy recovery, 3 HTTPS, 4 package, 5 diagnostics, 6 client, 7 system proxy, 8 core still active.",
            "HappRS @TAG@");
        return code;
#else
        try { return Run(); }
        catch (Exception e) { Console.WriteLine("Lab error: " + e.GetType().Name); return 4; }
        finally { Console.WriteLine("Press Enter to close."); Console.ReadLine(); }
#endif
    }
}
