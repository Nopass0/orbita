package dev.orbita.ballot;

import android.app.Activity;
import android.os.Bundle;
import android.view.View;
import android.widget.TextView;

import java.util.HashMap;
import java.util.Map;

/** The two controls share one Activity-local tally. Reset removes both entries. */
public final class BallotActivity extends Activity {
    private final Map<String, Integer> votes = new HashMap<>(2);
    private TextView title;

    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        setContentView(R.layout.main);
        title = (TextView) findViewById(R.id.title);
        showVotes();
    }

    public void cedar(View button) {
        votes.put("Cedar", votes.getOrDefault("Cedar", 0) + 1);
        showVotes();
    }

    public void pine(View button) {
        votes.put("Pine", votes.getOrDefault("Pine", 0) + 1);
        showVotes();
    }

    public void reset(View button) {
        votes.clear();
        showVotes();
    }

    private void showVotes() {
        HashMap<String, Integer> snapshot = new HashMap<>(votes);
        int cedar = snapshot.getOrDefault("Cedar", 0);
        int pine = snapshot.getOrDefault("Pine", 0);
        title.setText("Cedar " + cedar + "   Pine " + pine);
    }
}
