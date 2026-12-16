"""Generate and independently verify the local BC4 roughness reference in a fresh directory."""
from hashlib import sha256
from pathlib import Path
import subprocess
import sys

from PIL import Image, ImageChops


def main(cli: str) -> None:
    width, height = 512, 256
    work = Path("fixture5")
    work.mkdir(exist_ok=False)

    def value(x, y):
        return 128 + (x // 4 + y // 4 - 95) // 5

    pixels = bytes(value(x, y) for y in range(height) for x in range(width))
    image = Image.frombytes("L", (width, height), pixels)
    png = work / "linear_roughness_R8.png"
    image.save(png)
    source = work / "original.bc4"
    source.write_bytes(b"".join(bytes([value(x, y)]) + bytes(7)
                                for y in range(0, height, 4) for x in range(0, width, 4)))
    candidate = work / "roughness.ntc"
    with (work / "train.log").open("w") as log:
        subprocess.run([cli, png, "--compress", "--bitsPerPixel", "3.75", "--randomSeed", "620",
                        "--trainingSteps", "18000", "--saveCompressed", candidate, "--gdeflate", "none"],
                       stdout=log, check=True)
    subprocess.run([cli, "--vk", "--no-coopVec", "--no-dithering", "--loadCompressed", candidate,
                    "--describe", "--saveImages", work / "out"], check=True)
    with Image.open(work / "out" / png.name) as decoded:
        difference = ImageChops.difference(image, decoded.convert("RGB").getchannel(0))
    print("Maximum error in UNORM8 units", difference.getextrema()[1])
    if difference.getextrema()[1] > 2:
        raise ValueError("Reference check failed")
    for path in (candidate, source):
        data = path.read_bytes()
        print(path.name, len(data), sha256(data).hexdigest().upper())


if __name__ == "__main__":
    main(sys.argv[1])
