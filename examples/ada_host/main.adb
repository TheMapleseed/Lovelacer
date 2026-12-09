-- Ada host sample over Lovelacer thick binding (featureset E5).
-- Requires GNAT + liblovelacer. See bindings/ada/README.rst.

with Ada.Text_IO;
with Interfaces.C;
with Interfaces.C.Strings;
with Lovelacer;
with Lovelacer.Thick;
with System;

procedure Main is
   use type Interfaces.C.int;

   function Ok_Unit (Userdata : System.Address) return Interfaces.C.int
     with Convention => C;

   function Ok_Unit (Userdata : System.Address) return Interfaces.C.int is
      pragma Unreferenced (Userdata);
   begin
      return Lovelacer.OK;
   end Ok_Unit;

   Name : Interfaces.C.Strings.chars_ptr :=
     Interfaces.C.Strings.New_String ("ada_ok");
   Rc   : Interfaces.C.int;
   Eng  : Lovelacer.Thick.Handle;
   Restarts : Interfaces.C.unsigned := 0;
begin
   Rc := Lovelacer.Register_Unit (Name, Ok_Unit'Access, System.Null_Address);
   Interfaces.C.Strings.Free (Name);
   if Rc /= Lovelacer.OK then
      Ada.Text_IO.Put_Line ("register failed");
      return;
   end if;
   Rc := Lovelacer.Maybe_Run_Worker;
   pragma Unreferenced (Rc);

   Eng := Lovelacer.Thick.Create
     (Terminal   => Lovelacer.TERMINAL_RETURN_ERROR,
      In_Process => True);
   Lovelacer.Thick.Run (Eng, "ada_ok", Restarts);
   Ada.Text_IO.Put_Line
     ("ada_host ok restarts=" & Interfaces.C.unsigned'Image (Restarts));
   Lovelacer.Thick.Destroy (Eng);
end Main;
