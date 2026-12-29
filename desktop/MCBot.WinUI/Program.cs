using Microsoft.UI.Dispatching;
using Microsoft.UI.Windowing;
using Microsoft.UI.Xaml;

namespace MCBot;

internal static class Program
{
    [STAThread]
    public static void Main(string[] args)
    {
        // A CLI request must never start a GUI, even if a file was renamed.
        if (args.Length > 0 && (args[0] != "--verify" || args.Length < 2)) return;
        using var activation = new EventWaitHandle(false, EventResetMode.AutoReset,
            args.Length == 0 ? @"Local\JamesHardene.MCBot.WinUI.Activate" : null, out var primary);
        if (args.Length == 0 && !primary) { activation.Set(); return; }
        WinRT.ComWrappersSupport.InitializeComWrappers();
        RegisteredWaitHandle? listener = null;
        Application.Start(_ =>
        {
            var queue = DispatcherQueue.GetForCurrentThread();
            SynchronizationContext.SetSynchronizationContext(new DispatcherQueueSynchronizationContext(queue));
            new App();
            listener = ThreadPool.RegisterWaitForSingleObject(activation, (_,_) => queue.TryEnqueue(() =>
            {
                if (App.Main is not {} window || App.Closing) return;
                if (window.AppWindow.Presenter is OverlappedPresenter { State: OverlappedPresenterState.Minimized } presenter)
                    presenter.Restore();
                window.Activate();
            }), null, Timeout.Infinite, false);
        });
        listener?.Unregister(null);
    }
}
