package dev.orbita.members;

import android.app.Activity;
import android.os.Bundle;
import android.view.View;
import android.widget.TextView;

import java.util.HashSet;
import java.util.Set;

/** The same guest can check in only once. The Activity owns the list. */
public final class MemberActivity extends Activity {
    private final Set<String> guests = new HashSet<>();
    private TextView title;

    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        setContentView(R.layout.main);
        title = (TextView) findViewById(R.id.title);
        title.setText("Guest list");
    }

    public void check(View button) {
        Set<String> roster = guests;
        boolean present;
        synchronized (roster) {
            present = roster.contains("Ada");
        }
        title.setText(present ? "Checked in" : "No entry");
    }

    public void add(View button) {
        Set<String> roster = guests;
        boolean added;
        synchronized (roster) {
            added = roster.add("Ada");
        }
        title.setText(added ? "Welcome, Ada" : "Already here");
    }
}
