using NUnit.Framework;

namespace Catalog.Tests
{
    public class SlugGeneratorTests
    {
        [Test]
        public void LowercasesAndHyphenates()
        {
            Assert.That(SlugGenerator.From("Red Shoes"), Is.EqualTo("red-shoes"));
        }

        [Test, Ignore("Unicode folding not implemented")]
        public void FoldsAccentedCharacters()
        {
            Assert.That(SlugGenerator.From("Crème Brûlée"), Is.EqualTo("creme-brulee"));
        }
    }
}
