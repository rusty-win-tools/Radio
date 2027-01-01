using Microsoft.UI.Xaml;

namespace RustyPreview;

internal sealed record RadioListing(int Index, string Number, string Title, string Subtitle,
    string Status, string Resume, string Description)
{
    public Visibility NumberVisibility => Number.Length == 0 ? Visibility.Collapsed : Visibility.Visible;
}

public sealed partial class RadioRows : ResourceDictionary
{
    public RadioRows() => InitializeComponent();
}
