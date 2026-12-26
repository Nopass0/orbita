package dev.orbita.camera;

import android.Manifest;
import android.app.Activity;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.graphics.Bitmap;
import android.os.Bundle;
import android.provider.MediaStore;
import android.view.View;
import android.widget.ImageView;
import android.widget.TextView;

/** Permission and taking a picture are two separate user decisions. */
public final class CameraActivity extends Activity implements View.OnClickListener {
    private TextView status;
    private ImageView image;

    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        setContentView(R.layout.main);
        status = (TextView) findViewById(R.id.status);
        image = (ImageView) findViewById(R.id.image);
        findViewById(R.id.shutter).setOnClickListener(this);
    }

    @Override public void onClick(View button) {
        if (checkSelfPermission(Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED) {
            capture();
        } else {
            requestPermissions(new String[] { Manifest.permission.CAMERA }, 31);
        }
    }

    @Override public void onRequestPermissionsResult(int code, String[] permissions, int[] grants) {
        if (code == 31 && grants.length == 1 && grants[0] == PackageManager.PERMISSION_GRANTED) {
            capture();
        } else {
            status.setText(R.string.denied);
        }
    }

    private void capture() {
        startActivityForResult(new Intent(MediaStore.ACTION_IMAGE_CAPTURE), 32);
    }

    @Override protected void onActivityResult(int code, int result, Intent data) {
        if (code == 32 && result == RESULT_OK) {
            Bitmap photo = (Bitmap) data.getExtras().get("data");
            image.setImageBitmap(photo);
            status.setText(getString(R.string.size, photo.getWidth(), photo.getHeight()));
        } else {
            status.setText(R.string.cancel);
        }
    }
}
