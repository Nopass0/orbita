package actions;

import android.content.Intent;
import android.net.Uri;
import android.preference.Preference;
import dev.orbita.voyage.SettingsFragment;

@SuppressWarnings("deprecation")
public final class Open implements Preference.OnPreferenceClickListener {
    public final SettingsFragment host;

    public Open(SettingsFragment host) {
        this.host = host;
    }

    @Override public boolean onPreferenceClick(Preference row) {
        SettingsFragment page = host;
        Intent request = new Intent(Intent.ACTION_VIEW);
        request.setData(Uri.parse("https://example.invalid/license"));
        page.startActivity(request);
        return true;
    }
}
