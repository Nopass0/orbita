import com.android.apksig.ApkVerifier;
import java.io.File;
import java.security.MessageDigest;
import java.util.HexFormat;

/** Verify the exact CopyText 1.0 signing certificate. No application class is loaded. */
public final class VerifyTextReceiver {
    public static void main(String[] args) throws Exception {
        ApkVerifier.Result result = new ApkVerifier.Builder(new File(args[0])).build().verify();
        if (!result.isVerified() || !result.isVerifiedUsingV2Scheme()
                || result.getSignerCertificates().size() != 1) {
            throw new IllegalArgumentException("unexpected signature scheme");
        }
        var cert = result.getSignerCertificates().get(0);
        var hash = MessageDigest.getInstance("SHA-256").digest(cert.getEncoded());
        if (cert.getVersion() != 1 || !HexFormat.of().formatHex(hash).equals(
                "f9500bafce430701538880bc386c35edbb32fba633e4f85dcee2de522d55e1f6")) {
            throw new IllegalArgumentException("unexpected CopyText certificate");
        }
        System.out.println("COPYTEXT_V2_X509_V1_PASS");
    }
}
