namespace MCBot.Core;

internal static class LocalDataReset
{
    public static async Task ResetAsync(BackendService backend,ChatHistoryStore history)
    {
        // The window may have lost its control subscription. Always let the authenticated
        // CLI check for a daemon, even when the cached UI status says it is stopped.
        await backend.StopAsync();
        await history.FlushAsync();
        await Task.Run(()=>DeleteFiles(backend.ConfigFilePath,backend.DataDirectory));
    }

    internal static void DeleteFiles(string config,string data)
    {
        var root=Path.GetDirectoryName(Path.GetFullPath(config))!;
        var files=new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        void Collect(string directory,string[] known,Func<string,bool> temporary)
        {
            if(!Directory.Exists(directory))return;
            if(File.GetAttributes(directory).HasFlag(FileAttributes.ReparsePoint))
                throw new IOException("数据目录是链接，无法安全清除。");
            foreach(var path in Directory.EnumerateFileSystemEntries(directory))
            {
                var name=Path.GetFileName(path);
                if(!known.Contains(name,StringComparer.OrdinalIgnoreCase)&&!temporary(name))continue;
                if((File.GetAttributes(path)&(FileAttributes.Directory|FileAttributes.ReparsePoint|FileAttributes.ReadOnly))!=0)
                    throw new IOException($"无法删除 {name}，请检查文件类型和权限。");
                files.Add(path);
            }
        }
        static bool Temporary(string name,string prefix,bool guid=false)
        {
            if(!name.StartsWith(prefix+".",StringComparison.OrdinalIgnoreCase)||!name.EndsWith(".tmp",StringComparison.OrdinalIgnoreCase)
                ||name.Length<=prefix.Length+5)return false;
            var id=name[(prefix.Length+1)..^4];
            return guid?Guid.TryParseExact(id,"N",out _):uint.TryParse(id,out _);
        }
        var filename=Path.GetFileName(config);
        if(File.Exists(config+".lock"))throw new IOException("配置文件正在写入，请稍后重试。");
        Collect(root,[filename,"chat-history.json","setup-state.json","setup-state.json.tmp","login-password.json",
            "login-password.json.tmp","crash.txt"],name=>Temporary(name,filename)||Temporary(name,"chat-history.json",true));
        Collect(data,["status.json","control.json","mcbot.log","runtime.log","control.json.daemon.lock","control.json.operation.lock"],
            name=>Temporary(name,"status")||Temporary(name,"control"));

        // No recursive removal. Open the whole set before deleting any file so that an
        // active daemon, busy log, or denied file aborts before the first deletion.
        var handles=new List<FileStream>();
        try
        {
            foreach(var path in files)handles.Add(File.Open(path,FileMode.Open,FileAccess.Read,FileShare.Delete));
            foreach(var path in files)File.Delete(path);
        }
        finally{foreach(var handle in handles)handle.Dispose();}
    }
}
