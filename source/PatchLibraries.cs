// Build step. Two of the bundled libraries run code in the background with no error handling, so a
// small hiccup (such as a device being plugged in) closes the whole app. This wraps those methods in
// a try/catch and changes nothing else.
// Usage: PatchLibraries <folder with original dlls> <output folder>
using System;
using System.IO;
using System.Linq;
using Mono.Cecil;
using Mono.Cecil.Cil;

static class PatchLibraries
{
    static void Main(string[] args)
    {
        Patch(args, "DiskInfoToolkit.dll", "DiskInfoToolkit.StorageManager", "HandleUnpartitionedDrive", "HandleDriveWithDriveLetterAdded", "HandleDriveWithDriveLetterRemoved");
        Patch(args, "RAMSPDToolkit-NDD.dll", "RAMSPDToolkit.SPD.SPDAccessor", "Finalize");
        Patch(args, "RAMSPDToolkit-NDD.dll", "RAMSPDToolkit.I2CSMBus.Interop.AMD.AtiAdlModule", "Finalize");
    }

    static void Patch(string[] folders, string file, string type, params string[] methods)
    {
        var output = Path.Combine(folders[1], file);
        var source = File.Exists(output) ? output : Path.Combine(folders[0], file);
        var resolver = new DefaultAssemblyResolver();
        resolver.AddSearchDirectory(folders[0]);
        using (var module = ModuleDefinition.ReadModule(new MemoryStream(File.ReadAllBytes(source)), new ReaderParameters { AssemblyResolver = resolver }))
        {
            var owner = module.GetType(type);
            foreach (var name in methods) Wrap(module, owner, owner.Methods.Single(m => m.Name == name));
            module.Write(output);
        }
        Console.WriteLine(file + ": wrapped " + string.Join(", ", methods));
    }

    static void Wrap(ModuleDefinition module, TypeDefinition owner, MethodDefinition method)
    {
        var inner = new MethodDefinition(method.Name + "Unguarded", MethodAttributes.Private | MethodAttributes.HideBySig | (method.IsStatic ? MethodAttributes.Static : 0), method.ReturnType);
        foreach (var p in method.Parameters) inner.Parameters.Add(p);
        inner.Body = method.Body;
        owner.Methods.Add(inner);

        var parameters = method.Parameters.Select(p => new ParameterDefinition(p.Name, p.Attributes, p.ParameterType)).ToList();
        method.Parameters.Clear();
        foreach (var p in parameters) method.Parameters.Add(p);
        var body = method.Body = new MethodBody(method);
        var il = body.GetILProcessor();
        var exit = il.Create(OpCodes.Ret);
        var start = il.Create(OpCodes.Nop);
        il.Append(start);
        if (!method.IsStatic) il.Emit(OpCodes.Ldarg_0);
        foreach (var p in method.Parameters) il.Emit(OpCodes.Ldarg, p);
        il.Emit(OpCodes.Call, inner);
        il.Emit(OpCodes.Leave, exit);
        var caught = il.Create(OpCodes.Pop);
        il.Append(caught);
        il.Emit(OpCodes.Leave, exit);
        il.Append(exit);
        var corlib = module.AssemblyReferences.First(a => a.Name == "mscorlib" || a.Name == "netstandard" || a.Name == "System.Runtime");
        body.ExceptionHandlers.Add(new ExceptionHandler(ExceptionHandlerType.Catch)
        {
            TryStart = start, TryEnd = caught, HandlerStart = caught, HandlerEnd = exit,
            CatchType = new TypeReference("System", "Exception", module, corlib)
        });
    }
}
