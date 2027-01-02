package dev.orbita.visits;

import android.app.Activity;
import android.content.Intent;
import android.os.Bundle;
import android.view.View;
import android.widget.TextView;

import static android.view.WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON;

/** A normal APK. No access to the host, wall clock or a lifecycle test API. */
public final class VisitsActivity extends Activity {
    private TextView title;
    private int starts, resumes, pauses, stops, restarts;

    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        getWindow().addFlags(FLAG_KEEP_SCREEN_ON);
        setContentView(R.layout.main);
        title = (TextView) findViewById(R.id.title);
    }

    @Override protected void onStart() {
        super.onStart();
        starts++;
    }

    @Override protected void onResume() {
        super.onResume();
        resumes++;
        if (restarts != stops || starts != resumes || pauses != stops || starts != 1 + pauses) {
            title.setText("Unexpected order");
        } else {
            title.setText("Visits " + resumes + "   Pauses " + pauses);
        }
    }

    @Override protected void onPause() {
        pauses++;
        title.setText("Paused");
        super.onPause();
    }

    @Override protected void onStop() {
        super.onStop();
        stops++;
    }

    @Override protected void onRestart() {
        super.onRestart();
        restarts++;
    }

    public void open(View view) {
        startActivity(new Intent(this, DetailActivity.class));
    }

    public void release(View view) {
        getWindow().clearFlags(FLAG_KEEP_SCREEN_ON);
    }

    public void retain(View view) {
        getWindow().setFlags(FLAG_KEEP_SCREEN_ON, FLAG_KEEP_SCREEN_ON);
    }
}
