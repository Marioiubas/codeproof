namespace Serilog.Sinks.File;

public abstract class FileLifecycleHooks
{
    /// <summary>
    /// Called before an obsolete (rolling) log file is deleted.
    /// This can be used to copy old logs to an archive location or send to a backup server.
    /// </summary>
    /// <param name="path">The full path to the file being deleted.</param>
    public virtual void OnFileDeleting(string path) {}
}
