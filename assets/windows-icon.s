// PE resource directories use section-relative offsets; data descriptors use an RVA.
// each_frame is generated from the ICONDIR in liuflow.ico by build.rs.
.section .rsrc$01,"dr"
.balign 4
.Lroot:
.macro directory count
    .zero 12
    .short 0, \count
.endm
.macro child id, target
    .long \id, 0x80000000 + (\target - .Lroot)
.endm
.macro icon_name id, offset, size
    child \id, .Llanguage\id
.endm
.macro icon_language id, offset, size
.Llanguage\id:
    directory 1
    .long 0, .Ldata\id - .Lroot
.Ldata\id:
    .rva {payload} + \offset
    .long \size, 0, 0
.endm

    directory 2
    child 3, .Licons                 // RT_ICON
    child 14, .Lgroups               // RT_GROUP_ICON
.Licons:
    directory frame_count
    each_frame icon_name
.Lgroups:
    directory 1
    child 1, .Lgroup_language        // Application icon, resource ID 1
.Lgroup_language:
    directory 1
    .long 0, .Lgroup_data - .Lroot
.Lgroup_data:
    .rva {payload} + group_offset
    .long group_size, 0, 0
    each_frame icon_language
.text
