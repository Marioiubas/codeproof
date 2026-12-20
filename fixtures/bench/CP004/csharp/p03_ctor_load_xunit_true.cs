using System;
using System.Collections.Immutable;
using System.Linq;
using System.Reflection;
using System.Runtime.Loader;
using Microsoft.CodeAnalysis.Test.Utilities;
using Roslyn.Test.Utilities;
using Roslyn.Utilities;
using Xunit;

namespace Microsoft.CodeAnalysis.UnitTests;

public sealed class CompilerResolverTests : IDisposable
{
    public TempRoot TempRoot { get; }
    public ImmutableArray<string?> DefaultLoadContextAssemblies { get; }
    public AssemblyLoadContext CompilerContext { get; }
    public AssemblyLoadContext ScratchContext { get; }
    public Assembly AssemblyInCompilerContext { get; }
    internal AnalyzerAssemblyLoader Loader { get; }

    public CompilerResolverTests()
    {
        // Ensure that Xunit dependencies are loaded.
        Assert.True(true);

        TempRoot = new TempRoot();
        DefaultLoadContextAssemblies = AssemblyLoadContext.Default.Assemblies.SelectAsArray(a => a.FullName);
        CompilerContext = new AssemblyLoadContext(nameof(CompilerResolverTests), isCollectible: true);
        AssemblyInCompilerContext = CompilerContext.LoadFromAssemblyPath(typeof(AnalyzerAssemblyLoader).Assembly.Location);
        ScratchContext = new AssemblyLoadContext("Scratch", isCollectible: true);
        Loader = new AnalyzerAssemblyLoader([], [AnalyzerAssemblyLoader.DiskAnalyzerAssemblyResolver], CompilerContext);
    }
}
