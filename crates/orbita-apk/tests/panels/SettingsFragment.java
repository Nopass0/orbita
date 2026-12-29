package dev.orbita.panels;

import android.os.Bundle;
import android.preference.Preference;
import android.preference.PreferenceCategory;
import android.preference.PreferenceFragment;

@SuppressWarnings("deprecation")
public final class SettingsFragment extends PreferenceFragment {
    @Override public void onCreate(Bundle state) {
        super.onCreate(state);
        addPreferencesFromResource(R.xml.settings);
        PreferenceCategory group = (PreferenceCategory) findPreference("reader");
        Preference hidden = findPreference("legacy");
        if (group != null && hidden != null) {
            group.removePreference(hidden);
        }
        Preference status = findPreference("file");
        if (status != null) {
            status.setSummary("Plain text");
        }
    }
}
