package dev.orbita.voyage;

import android.os.Bundle;
import android.preference.Preference;
import android.preference.PreferenceFragment;
import actions.Open;

@SuppressWarnings("deprecation")
public final class SettingsFragment extends PreferenceFragment {
    @Override public void onCreate(Bundle state) {
        super.onCreate(state);
        addPreferencesFromResource(R.xml.settings);
        Preference license = findPreference("license");
        if (license != null) {
            license.setOnPreferenceClickListener(new Open(this));
        }
    }
}
