import com.android.apksig.ApkSigner;
import com.android.apksig.ApkVerifier;
import com.android.apksig.KeyConfig;
import java.io.File;
import java.io.FileInputStream;
import java.security.KeyStore;
import java.security.PrivateKey;
import java.security.cert.X509Certificate;
import java.util.List;

/** The disposable test key never leaves the build directory. */
public final class Sign {
    public static void main(String[] args) throws Exception {
        File output = new File(args[0]);
        if (args.length == 3) {
            char[] password = "temporary-counter".toCharArray();
            KeyStore keys = KeyStore.getInstance("PKCS12");
            try (FileInputStream input = new FileInputStream(args[1])) {
                keys.load(input, password);
            }
            X509Certificate cert = (X509Certificate) keys.getCertificate("counter");
            PrivateKey key = (PrivateKey) keys.getKey("counter", password);
            ApkSigner.SignerConfig signer = new ApkSigner.SignerConfig.Builder(
                    "counter", new KeyConfig.Jca(key), List.of(cert)).build();
            new ApkSigner.Builder(List.of(signer))
                    .setMinSdkVersion(26)
                    .setV1SigningEnabled(false)
                    .setV2SigningEnabled(true)
                    .setV3SigningEnabled(false)
                    .setV4SigningEnabled(false)
                    .setInputApk(new File(args[2]))
                    .setOutputApk(output)
                    .build().sign();
        }
        ApkVerifier.Result result = new ApkVerifier.Builder(output).build().verify();
        if (!result.isVerified() || !result.isVerifiedUsingV2Scheme()) {
            throw new IllegalStateException("Invalid Android signature " + result.getErrors());
        }
        System.out.println("Android ApkVerifier v2 OK");
    }
}
