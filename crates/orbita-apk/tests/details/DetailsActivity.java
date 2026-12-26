package dev.orbita.details;

import android.app.Activity;
import android.app.DownloadManager;
import android.net.Uri;
import android.os.Bundle;
import android.view.View;
import android.widget.Button;
import android.widget.EditText;
import android.widget.LinearLayout;
import android.widget.TextView;

/** A request by the app, never consent on behalf of the user. */
public final class DetailsActivity extends Activity implements View.OnClickListener {
    private EditText source;

    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        LinearLayout column = new LinearLayout(this);
        column.setOrientation(LinearLayout.VERTICAL);
        TextView title = new TextView(this);
        title.setText("Download details");
        TextView label = new TextView(this);
        label.setText("Host and file name");
        source = new EditText(this);
        source.setText("https://github.com/Appliberated/HelloWorldSelfAware/releases/download/"
                + "v1.1.0/HelloWorldSelfAware-1.1.0-android.apk");
        Button download = new Button(this);
        download.setText("Request download");
        download.setOnClickListener(this);
        column.addView(title);
        column.addView(label);
        column.addView(source);
        column.addView(download);
        setContentView(column);
    }

    @Override public void onClick(View view) {
        DownloadManager manager = (DownloadManager) getSystemService(DOWNLOAD_SERVICE);
        Uri location = Uri.parse(source.getText().toString());
        DownloadManager.Request request = new DownloadManager.Request(location);
        request.setTitle(location.getHost())
                .setDescription(location.getLastPathSegment())
                .setMimeType("application/vnd.android.package-archive");
        manager.enqueue(request);
    }
}
