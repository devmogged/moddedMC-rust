// Non-Windows companion to stage-cindervane-pack.ps1. The pinned JAR is
// read as data, never added to the class path. Emit two PNG lines per path
// in caller order, top half first, without temporary images.
import java.awt.image.BufferedImage;
import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.util.Base64;
import java.util.zip.ZipFile;
import javax.imageio.ImageIO;

class SplitIgnivorusFrames {
    public static void main(String[] args) throws IOException {
        ImageIO.setUseCache(false);
        try (var jar = new ZipFile(args[0])) {
            for (int i = 1; i < args.length; i++) {
                var entry = jar.getEntry(args[i]);
                if (entry == null) throw new IOException("Missing release flipbook " + args[i]);
                BufferedImage image;
                try (var stream = jar.getInputStream(entry)) {
                    image = ImageIO.read(stream);
                }
                if (image == null || image.getHeight() % 2 != 0) {
                    throw new IOException("Invalid two-frame flipbook " + args[i]);
                }
                int height = image.getHeight() / 2;
                for (int frame = 0; frame < 2; frame++) {
                    var half = image.getSubimage(0, frame * height, image.getWidth(), height);
                    var bytes = new ByteArrayOutputStream();
                    if (!ImageIO.write(half, "png", bytes)) throw new IOException("No PNG writer");
                    System.out.println(Base64.getEncoder().encodeToString(bytes.toByteArray()));
                }
            }
        }
    }
}
