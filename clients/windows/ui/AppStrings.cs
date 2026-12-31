// SPDX-License-Identifier: MIT
using Microsoft.Windows.ApplicationModel.Resources;

namespace Vault.Desktop;

// Override only the application's resource context. The OS language stays untouched.
internal sealed class AppStrings
{
    internal static readonly string[] Languages = ["system", "en", "zh-Hans", "zh-Hant", "ja", "es"];
    private readonly ResourceManager manager = new();
    private readonly ResourceLoader system = new();
    private readonly string path = Path.Combine(Environment.GetFolderPath(
        Environment.SpecialFolder.LocalApplicationData), "Vault", "language.txt");
    private ResourceContext? context;
    public int Selected { get; private set; }

    public AppStrings()
    {
        try
        {
            if (File.Exists(path))
            {
                int index = Array.IndexOf(Languages, File.ReadAllText(path).Trim());
                if (index > 0) Set(index);
            }
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException) { }
    }

    private ResourceContext Context(string language)
    {
        var result = manager.CreateResourceContext();
        result.QualifierValues["Language"] = language;
        return result;
    }

    private void Set(int index)
    {
        context = index == 0 ? null : Context(Languages[index]);
        Selected = index;
    }

    public string GetString(string key) => context is null ? system.GetString(key) :
        manager.MainResourceMap.GetValue("Resources/" + key, context).ValueAsString;

    public string[] Names() => Languages.Select((tag, i) => i == 0 ? GetString("language_system") :
        manager.MainResourceMap.GetValue("Resources/language_native", Context(tag)).ValueAsString).ToArray();

    public void Select(int index)
    {
        Directory.CreateDirectory(Path.GetDirectoryName(path)!);
        File.WriteAllText(path, Languages[index]);
        Set(index);
    }
}
